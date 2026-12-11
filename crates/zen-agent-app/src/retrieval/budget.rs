//! Process-lifetime conservative credits and drop-safe concurrency reservations.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use time::OffsetDateTime;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::{ResearchDispatchCharge, ResearchDispatchId};

#[derive(Clone, Default)]
struct CreditState {
    runtime_used: u32,
    sessions: HashMap<(String, String), u32>,
    restored_dispatches: HashSet<ResearchDispatchId>,
    blocked: bool,
}
#[derive(Clone)]
pub struct WebCreditBudget {
    session_limit: u32,
    runtime_limit: u32,
    state: Arc<Mutex<CreditState>>,
}
pub struct WebCreditReservation {
    state: Arc<Mutex<CreditState>>,
    key: (String, String),
    credits: u32,
    dispatched: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebCreditUsage {
    pub runtime_used: u32,
    pub session_used: u32,
    pub session_count: usize,
    pub blocked: bool,
}
impl WebCreditBudget {
    pub(crate) fn with_limits(&self, session_limit: u32, runtime_limit: u32) -> Self {
        Self {
            session_limit,
            runtime_limit,
            state: self.state.clone(),
        }
    }
    pub fn new(session_limit: u32, runtime_limit: u32) -> Self {
        Self {
            session_limit,
            runtime_limit,
            state: Arc::new(Mutex::new(CreditState::default())),
        }
    }

    pub(crate) fn restore_research_dispatches(
        &self,
        charges: Vec<ResearchDispatchCharge>,
    ) -> Result<(), RetrievalError> {
        let invalid = || RetrievalError::new("web.grant_ledger_invalid");
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let mut restored = state.clone();
        for charge in charges {
            if !restored.restored_dispatches.insert(charge.id) {
                continue;
            }
            let workspace = charge.scope.workspace_id.0;
            let session = charge.scope.session_id.0.to_string();
            validate_key(&workspace)?;
            if !(1..=4).contains(&charge.credits) {
                return Err(invalid());
            }
            let session_used = restored.sessions.entry((workspace, session)).or_default();
            *session_used = session_used
                .checked_add(charge.credits)
                .ok_or_else(invalid)?;
            restored.runtime_used = restored
                .runtime_used
                .checked_add(charge.credits)
                .ok_or_else(invalid)?;
        }
        *state = restored;
        Ok(())
    }
    pub fn try_reserve(
        &self,
        workspace: &str,
        session: &str,
        credits: u32,
    ) -> Result<WebCreditReservation, RetrievalError> {
        let key = self.reserve_total(workspace, session, credits)?;
        Ok(WebCreditReservation {
            state: self.state.clone(),
            key,
            credits,
            dispatched: false,
        })
    }

    pub fn try_reserve_batch(
        &self,
        workspace: &str,
        session: &str,
        estimates: &[u32],
    ) -> Result<Vec<WebCreditReservation>, RetrievalError> {
        let total = estimates.iter().try_fold(0u32, |sum, &estimate| {
            if estimate == 0 {
                return Err(zen_agent_domain::invalid_argument());
            }
            sum.checked_add(estimate)
                .ok_or_else(zen_agent_domain::invalid_argument)
        })?;
        let key = self.reserve_total(workspace, session, total)?;
        Ok(estimates
            .iter()
            .map(|&credits| WebCreditReservation {
                state: self.state.clone(),
                key: key.clone(),
                credits,
                dispatched: false,
            })
            .collect())
    }

    fn reserve_total(
        &self,
        workspace: &str,
        session: &str,
        credits: u32,
    ) -> Result<(String, String), RetrievalError> {
        validate_key(workspace)?;
        validate_key(session)?;
        if credits == 0 {
            return Err(zen_agent_domain::invalid_argument());
        }
        let exhausted = || RetrievalError::new("web.budget_exhausted");
        if !(1..=20).contains(&self.session_limit) || !(1..=200).contains(&self.runtime_limit) {
            return Err(exhausted());
        }
        let key = (workspace.to_owned(), session.to_owned());
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.blocked {
            return Err(RetrievalError::new("web.usage_contract_changed"));
        }
        let session_used = state.sessions.get(&key).copied().unwrap_or(0);
        let session_next = session_used.checked_add(credits).ok_or_else(exhausted)?;
        let runtime_next = state
            .runtime_used
            .checked_add(credits)
            .ok_or_else(exhausted)?;
        if session_next > self.session_limit || runtime_next > self.runtime_limit {
            return Err(exhausted());
        }
        // Check both dimensions and update them in the same short critical section.
        // No rejected request creates an entry. Each retained entry costs >=1 credit.
        state.sessions.insert(key.clone(), session_next);
        state.runtime_used = runtime_next;
        Ok(key)
    }
    pub fn usage(&self, workspace: &str, session: &str) -> WebCreditUsage {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        WebCreditUsage {
            runtime_used: state.runtime_used,
            session_used: *state
                .sessions
                .get(&(workspace.to_owned(), session.to_owned()))
                .unwrap_or(&0),
            session_count: state.sessions.len(),
            blocked: state.blocked,
        }
    }
}
impl WebCreditReservation {
    pub fn settle_search_result(
        &mut self,
        result: anyhow::Result<zen_agent_domain::WebSearchResult>,
    ) -> anyhow::Result<zen_agent_domain::WebSearchResult> {
        // Preserve provider failure evidence; only a validated result can report usage.
        let result = result?;
        self.settle_reported(result.usage.provider_reported_credits)?;
        Ok(result)
    }
    /// Set immediately before entering the provider port. It does not assert that
    /// a remote request executed. All subsequent errors/cancellation retain credits.
    pub fn mark_dispatched(&mut self) {
        self.dispatched = true;
    }
    pub(crate) fn commit_dispatch(&mut self) -> Result<(), RetrievalError> {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.blocked {
            return Err(RetrievalError::new("web.usage_contract_changed"));
        }
        self.dispatched = true;
        Ok(())
    }
    pub(crate) fn ensure_dispatch_available(&self) -> Result<(), RetrievalError> {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.blocked {
            return Err(RetrievalError::new("web.usage_contract_changed"));
        }
        Ok(())
    }
    pub fn settle_reported(&mut self, credits: Option<u32>) -> Result<(), RetrievalError> {
        if !self.dispatched {
            return Err(zen_agent_domain::invalid_argument());
        }
        if credits.is_some_and(|reported| reported > self.credits) {
            self.state.lock().unwrap_or_else(|p| p.into_inner()).blocked = true;
            return Err(RetrievalError::new("web.usage_contract_changed")
                .with_dispatched(true)
                .with_credit_evidence(self.credits, credits.expect("checked Some")));
        }
        // Missing, zero and lower reported usage never reduce conservative charges.
        // Settlement is idempotent and has no second debit or refund.
        Ok(())
    }
}
impl Drop for WebCreditReservation {
    fn drop(&mut self) {
        if self.dispatched {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.runtime_used -= self.credits;
        if let Some(used) = state.sessions.get_mut(&self.key) {
            *used -= self.credits;
            if *used == 0 {
                state.sessions.remove(&self.key);
            }
        }
    }
}

struct SessionSlots {
    semaphore: Arc<Semaphore>,
    users: usize,
}
struct ConcurrencyState {
    global: Arc<Semaphore>,
    sessions: Mutex<HashMap<String, SessionSlots>>,
}
#[derive(Clone)]
pub struct WebConcurrency {
    state: Arc<ConcurrencyState>,
}
struct SessionRegistration {
    state: Arc<ConcurrencyState>,
    session: String,
    semaphore: Arc<Semaphore>,
}
pub struct WebConcurrencyLease {
    local: Option<OwnedSemaphorePermit>,
    registration: Option<SessionRegistration>,
    global: Option<OwnedSemaphorePermit>,
}
impl Default for WebConcurrency {
    fn default() -> Self {
        Self {
            state: Arc::new(ConcurrencyState {
                global: Arc::new(Semaphore::new(8)),
                sessions: Mutex::new(HashMap::new()),
            }),
        }
    }
}
impl WebConcurrency {
    pub fn new() -> Self {
        Self::default()
    }
    pub async fn acquire(
        &self,
        session: &str,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
    ) -> Result<WebConcurrencyLease, RetrievalError> {
        validate_key(session)?;
        if cancellation.is_cancelled() {
            return Err(RetrievalError::new("retrieval.cancelled"));
        }
        let remaining: std::time::Duration = (deadline - OffsetDateTime::now_utc())
            .try_into()
            .map_err(|_| RetrievalError::new("web.timeout"))?;
        let deadline = tokio::time::Instant::now()
            .checked_add(remaining)
            .ok_or_else(|| RetrievalError::new("web.timeout"))?;
        let global = wait_slot(self.state.global.clone(), deadline, cancellation).await?;
        // A global slot is held before allocating any session registration. Thus
        // arbitrary queued session IDs cannot grow the map beyond eight entries.
        let registration = {
            let mut sessions = self
                .state
                .sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let entry = sessions
                .entry(session.to_owned())
                .or_insert_with(|| SessionSlots {
                    semaphore: Arc::new(Semaphore::new(2)),
                    users: 0,
                });
            entry.users += 1;
            SessionRegistration {
                state: self.state.clone(),
                session: session.to_owned(),
                semaphore: entry.semaphore.clone(),
            }
        };
        let local = wait_slot(registration.semaphore.clone(), deadline, cancellation).await?;
        Ok(WebConcurrencyLease {
            local: Some(local),
            registration: Some(registration),
            global: Some(global),
        })
    }
    /// Available global slots and retained session registrations, for diagnostics.
    pub fn available_slots(&self) -> (usize, usize) {
        (
            self.state.global.available_permits(),
            self.state
                .sessions
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .len(),
        )
    }
}
async fn wait_slot(
    semaphore: Arc<Semaphore>,
    deadline: tokio::time::Instant,
    cancellation: &CancellationToken,
) -> Result<OwnedSemaphorePermit, RetrievalError> {
    tokio::select! {
        biased;
        _=cancellation.cancelled()=>Err(RetrievalError::new("retrieval.cancelled")),
        _=tokio::time::sleep_until(deadline)=>Err(RetrievalError::new("web.timeout")),
        permit=semaphore.acquire_owned()=>permit.map_err(|_|RetrievalError::new("retrieval.runtime_required")),
    }
}
impl Drop for SessionRegistration {
    fn drop(&mut self) {
        let mut sessions = self
            .state
            .sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = sessions.get_mut(&self.session) {
            entry.users -= 1;
            if entry.users == 0 {
                sessions.remove(&self.session);
            }
        }
    }
}
impl Drop for WebConcurrencyLease {
    fn drop(&mut self) {
        // Remove local permit and registration before admitting another global user.
        self.local.take();
        self.registration.take();
        self.global.take();
    }
}
fn validate_key(value: &str) -> Result<(), RetrievalError> {
    if value.trim().is_empty() || value.len() > 128 {
        Err(zen_agent_domain::invalid_argument())
    } else {
        Ok(())
    }
}
