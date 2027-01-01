use crate::{CancelTurnInput, CancelTurnOutcome, CancelTurnResult};
use anyhow::{anyhow, Result};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(crate) const TURN_CANCELLATION_DEADLINE: std::time::Duration =
    std::time::Duration::from_secs(30);
pub(crate) const MAX_CANCEL_REQUEST_ID_CHARS: usize = 128;
pub(crate) const MAX_CANCEL_REASON_CHARS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnPhase {
    Model,
    Tool,
    Approval,
    Continuation,
}

pub(crate) struct InteractionApprovalReplay {
    pub messages: Vec<zen_agent_domain::ModelMessage>,
    pub tool_call_id: String,
    pub remaining_model_steps: usize,
    pub unknown_or_invisible_reject_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnTerminalOutcome {
    Completed,
    Refused,
    Failed,
    Cancelled,
}

impl TurnTerminalOutcome {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "COMPLETED",
            Self::Refused => "REFUSED",
            Self::Failed => "FAILED",
            Self::Cancelled => "CANCELLED",
        }
    }
    const fn code(self) -> u8 {
        match self {
            Self::Completed => 1,
            Self::Refused => 2,
            Self::Failed => 3,
            Self::Cancelled => 4,
        }
    }
    fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Completed),
            2 => Some(Self::Refused),
            3 => Some(Self::Failed),
            4 => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TurnKey {
    pub session_id: String,
    pub turn_id: String,
}

struct ActiveTurnEntry {
    key: TurnKey,
    task_id: String,
    token: CancellationToken,
    terminal_winner: AtomicU8,
    terminal_persisted: AtomicBool,
    resolving_approval: AtomicBool,
    active_phases: AtomicUsize,
    phase_notify: Notify,
    terminal_notify: Notify,
    quarantined: AtomicBool,
    request_results: Mutex<HashMap<String, CancelTurnResult>>,
    actor: OnceLock<zen_agent_domain::ActorContext>,
    local_workbench: OnceLock<()>,
    interaction: OnceLock<(
        zen_agent_domain::ExecutionOrigin,
        Vec<zen_agent_domain::InteractionKind>,
    )>,
    interaction_claim: OnceLock<zen_agent_ports::InteractionClaim>,
    interaction_claim_closed: AtomicBool,
    interaction_approval_replay: Mutex<Option<InteractionApprovalReplay>>,
    prompt_sources: Mutex<Arc<[crate::knowledge::PromptSourceBinding]>>,
    interaction_model_route: Mutex<Option<(zen_agent_ports::ModelRouteDescriptor, Option<String>)>>,
    project_id: OnceLock<Option<zen_agent_domain::ProjectId>>,
    history_grant: OnceLock<crate::history::access::HistoryTurnGrant>,
    web_research_turn: OnceLock<crate::retrieval::research_grant::VerifiedWebResearchTurn>,
    delegated_research: OnceLock<crate::retrieval::research_run::DelegatedResearch>,
    research_resume: OnceLock<zen_agent_ports::ResearchResumeLease>,
    research_visible_evidence: Mutex<crate::retrieval::research_evidence::VisibleEvidence>,
    history_references: Mutex<Vec<crate::history::references::HistoryReferenceStore>>,
}
impl ActiveTurnEntry {
    fn revoke_history(&self) {
        if let Ok(stores) = self.history_references.lock() {
            for store in stores.iter() {
                store.revoke_turn(&self.key.session_id, &self.task_id, &self.key.turn_id);
            }
        }
    }
}
impl Drop for ActiveTurnEntry {
    fn drop(&mut self) {
        self.revoke_history();
    }
}

pub(crate) struct TurnPhaseGuard {
    entry: Arc<ActiveTurnEntry>,
    _phase: TurnPhase,
}
impl Drop for TurnPhaseGuard {
    fn drop(&mut self) {
        if self.entry.active_phases.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.entry.phase_notify.notify_waiters();
        }
    }
}

struct RecentTerminalEntry {
    key: TurnKey,
    outcome: TurnTerminalOutcome,
    last_event_sequence: u64,
    request_results: HashMap<String, CancelTurnResult>,
}
struct RegistryState {
    active_by_turn: HashMap<TurnKey, Arc<ActiveTurnEntry>>,
    active_by_session: HashMap<String, TurnKey>,
    recent_terminal: VecDeque<RecentTerminalEntry>,
}

impl RegistryState {
    fn remove_if_current(&mut self, context: &TurnExecutionContext) {
        let key = &context.entry.key;
        if self
            .active_by_turn
            .get(key)
            .is_some_and(|entry| Arc::ptr_eq(entry, &context.entry))
        {
            self.active_by_turn.remove(key);
            self.active_by_session.remove(&key.session_id);
        }
    }
}

#[derive(Clone)]
pub(crate) struct TurnCancellationRegistry {
    state: Arc<Mutex<RegistryState>>,
    recent_terminal_capacity: usize,
}
impl std::fmt::Debug for TurnCancellationRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnCancellationRegistry")
            .field("recent_terminal_capacity", &self.recent_terminal_capacity)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub(crate) struct TurnExecutionContext {
    entry: Arc<ActiveTurnEntry>,
    registry: TurnCancellationRegistry,
}

/// One response owns resolution until the authority accepts the decision.
/// On error or future cancellation, release only this provisional registration.
pub(crate) struct ApprovalTurnGuard {
    pub(crate) context: TurnExecutionContext,
    provisional: bool,
}

impl ApprovalTurnGuard {
    pub(crate) fn retain_turn(mut self) {
        self.provisional = false;
    }
}

impl Drop for ApprovalTurnGuard {
    fn drop(&mut self) {
        if self.provisional {
            self.context.registry.abandon(&self.context);
        }
        self.context
            .entry
            .resolving_approval
            .store(false, Ordering::Release);
    }
}

impl std::fmt::Debug for TurnExecutionContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnExecutionContext")
            .field("session_id", &self.entry.key.session_id)
            .field("turn_id", &self.entry.key.turn_id)
            .field("task_id", &self.entry.task_id)
            .finish_non_exhaustive()
    }
}
impl TurnExecutionContext {
    pub(crate) fn bind_delegated_actor(
        &self,
        session: &zen_agent_domain::SessionRecord,
        actor: Option<zen_agent_domain::ActorContext>,
    ) -> Result<()> {
        anyhow::ensure!(
            self.session_id() == session.session_id.0.to_string(),
            "subagent.session_mismatch"
        );
        if let Some(actor) = actor {
            anyhow::ensure!(
                actor.user_id() == session.owner_id,
                "subagent.owner_mismatch"
            );
            let _ = self.entry.actor.set(actor);
            let _ = self.entry.project_id.set(session.project_id);
        }
        Ok(())
    }

    pub(crate) fn bind_delegated_research(
        &self,
        research: crate::retrieval::research_run::DelegatedResearch,
    ) -> Result<()> {
        self.entry
            .delegated_research
            .set(research)
            .map_err(|_| anyhow!("subagent.research_already_bound"))
    }

    pub(crate) fn delegated_research(
        &self,
    ) -> Option<&crate::retrieval::research_run::DelegatedResearch> {
        self.entry.delegated_research.get()
    }

    pub(crate) fn bind_research_resume(
        &self,
        lease: zen_agent_ports::ResearchResumeLease,
    ) -> Result<()> {
        self.entry
            .research_resume
            .set(lease)
            .map_err(|_| anyhow!("subagent.resume_conflict"))
    }

    pub(crate) fn research_resume(&self) -> Option<&zen_agent_ports::ResearchResumeLease> {
        self.entry.research_resume.get()
    }

    pub(crate) fn set_research_visible_evidence(
        &self,
        evidence: crate::retrieval::research_evidence::VisibleEvidence,
    ) -> Result<()> {
        *self
            .entry
            .research_visible_evidence
            .lock()
            .map_err(|_| anyhow!("research.state_unavailable"))? = evidence;
        Ok(())
    }

    pub(crate) fn research_visible_evidence(
        &self,
    ) -> Result<crate::retrieval::research_evidence::VisibleEvidence> {
        Ok(self
            .entry
            .research_visible_evidence
            .lock()
            .map_err(|_| anyhow!("research.state_unavailable"))?
            .clone())
    }

    pub(crate) async fn bind_history_ingress(
        &self,
        session: &zen_agent_domain::SessionRecord,
        ingress: &crate::session::api::TrustedIngressContext,
    ) {
        self.bind_history_ingress_inner(session, ingress, None)
            .await;
    }

    pub(crate) async fn bind_history_ingress_with_sessions(
        &self,
        session: &zen_agent_domain::SessionRecord,
        ingress: &crate::session::api::TrustedIngressContext,
        sessions: &dyn zen_agent_ports::SessionStorePort,
    ) {
        self.bind_history_ingress_inner(session, ingress, Some(sessions))
            .await;
    }

    async fn bind_history_ingress_inner(
        &self,
        session: &zen_agent_domain::SessionRecord,
        ingress: &crate::session::api::TrustedIngressContext,
        sessions: Option<&dyn zen_agent_ports::SessionStorePort>,
    ) {
        if self.session_id() != session.session_id.0.to_string() {
            return;
        }
        if let Some(origin) = ingress.origin() {
            self.bind_interactions(
                origin,
                ingress.interaction_capabilities(session.owner_id).to_vec(),
            );
        }
        if ingress.is_local_workbench() {
            let _ = self.entry.local_workbench.set(());
        }
        if let Some(actor) = ingress.actor() {
            if actor.user_id() == session.owner_id {
                let _ = self.entry.actor.set(actor.clone());
                let _ = self.entry.project_id.set(session.project_id);
            }
        }
        // An unavailable filesystem root hides history; it must not take down
        // the prompt path when history is disabled or unconfigured.
        let grant = if session.owner_id == zen_agent_domain::UserId::local_single_user() {
            crate::history::access::HistoryTurnGrant::bind(session, ingress, self).await
        } else if let (Some(actor), Some(sessions)) = (ingress.actor(), sessions) {
            crate::history::access::HistoryTurnGrant::bind_team(
                session, actor, sessions, ingress, self,
            )
            .await
        } else {
            return;
        };
        if let Ok(grant) = grant {
            let _ = self.entry.history_grant.set(grant);
        }
    }

    pub(crate) fn project_id(&self) -> Option<zen_agent_domain::ProjectId> {
        self.entry.project_id.get().copied().flatten()
    }
    pub(crate) fn actor(&self) -> Option<&zen_agent_domain::ActorContext> {
        self.entry.actor.get()
    }

    pub(crate) fn is_local_workbench(&self) -> bool {
        self.entry.local_workbench.get().is_some()
    }

    pub(crate) fn web_research_turn(
        &self,
    ) -> Option<&crate::retrieval::research_grant::VerifiedWebResearchTurn> {
        self.entry.web_research_turn.get()
    }

    pub(crate) fn bind_accepted_web_research_turn(
        &self,
        session: &zen_agent_domain::SessionRecord,
        ingress: &crate::session::api::TrustedIngressContext,
    ) {
        if self.entry.web_research_turn.get().is_none()
            && self.session_id() == session.session_id.0.to_string()
        {
            if let Some(proof) = ingress.take_verified_web_research_turn(session, self.turn_id()) {
                let _ = self.entry.web_research_turn.set(proof);
            }
        }
    }

    pub(crate) fn bind_interactions(
        &self,
        origin: zen_agent_domain::ExecutionOrigin,
        capabilities: Vec<zen_agent_domain::InteractionKind>,
    ) {
        if !capabilities.is_empty() {
            let _ = self.entry.interaction.set((origin, capabilities));
        }
    }

    pub(crate) fn interactions(
        &self,
    ) -> Option<&(
        zen_agent_domain::ExecutionOrigin,
        Vec<zen_agent_domain::InteractionKind>,
    )> {
        self.entry.interaction.get()
    }

    pub(crate) fn bind_prompt_sources(&self, sources: &[crate::knowledge::PromptSourceBinding]) {
        *self.entry.prompt_sources.lock().unwrap() = Arc::from(sources);
    }

    pub(crate) fn prompt_sources(&self) -> Arc<[crate::knowledge::PromptSourceBinding]> {
        self.entry.prompt_sources.lock().unwrap().clone()
    }

    pub(crate) fn bind_interaction_claim(&self, claim: zen_agent_ports::InteractionClaim) {
        let _ = self.entry.interaction_claim.set(claim);
    }

    pub(crate) fn record_interaction_model_route(
        &self,
        route: &zen_agent_ports::ModelRouteDescriptor,
        fingerprint: Option<&str>,
    ) {
        *self.entry.interaction_model_route.lock().unwrap() =
            Some((route.clone(), fingerprint.map(str::to_owned)));
    }

    pub(crate) fn interaction_model_route(&self) -> Option<zen_agent_ports::ModelRouteDescriptor> {
        self.entry
            .interaction_model_route
            .lock()
            .unwrap()
            .as_ref()
            .map(|(route, _)| route.clone())
    }

    pub(crate) fn interaction_model_binding(
        &self,
    ) -> Option<(zen_agent_ports::ModelRouteDescriptor, Option<String>)> {
        self.entry.interaction_model_route.lock().unwrap().clone()
    }

    pub(crate) fn check_spawn_route(
        &self,
        route: &zen_agent_ports::ModelRouteDescriptor,
        fingerprint: Option<&str>,
    ) -> Result<()> {
        let binding = self.entry.interaction_model_route.lock().unwrap();
        anyhow::ensure!(
            binding.as_ref().is_some_and(|(used, endpoint)| {
                used == route && endpoint.as_deref() == fingerprint
            }),
            "subagent.model_route_unavailable"
        );
        Ok(())
    }

    pub(crate) fn interaction_claim(&self) -> Option<&zen_agent_ports::InteractionClaim> {
        self.entry.interaction_claim.get()
    }

    pub(crate) fn active_interaction_claim(&self) -> Option<&zen_agent_ports::InteractionClaim> {
        self.interaction_claim()
            .filter(|_| !self.entry.interaction_claim_closed.load(Ordering::Acquire))
    }

    pub(crate) fn close_interaction_claim(&self) {
        self.entry
            .interaction_claim_closed
            .store(true, Ordering::Release);
    }

    pub(crate) fn save_interaction_approval_replay(&self, replay: InteractionApprovalReplay) {
        *self.entry.interaction_approval_replay.lock().unwrap() = Some(replay);
    }

    pub(crate) fn take_interaction_approval_replay(&self) -> Option<InteractionApprovalReplay> {
        self.entry
            .interaction_approval_replay
            .lock()
            .unwrap()
            .take()
    }
    pub(crate) fn history_grant(&self) -> Option<&crate::history::access::HistoryTurnGrant> {
        self.entry.history_grant.get()
    }

    pub(crate) fn history_lease(&self) -> TurnHistoryLease {
        TurnHistoryLease {
            entry: Arc::downgrade(&self.entry),
            registry: Arc::downgrade(&self.registry.state),
        }
    }
    pub(crate) fn session_id(&self) -> &str {
        &self.entry.key.session_id
    }
    pub(crate) fn turn_id(&self) -> &str {
        &self.entry.key.turn_id
    }
    #[allow(dead_code)] // phase token introspection
    pub(crate) fn task_id(&self) -> &str {
        &self.entry.task_id
    }
    pub(crate) fn confirmed_cancelled(&self) -> bool {
        self.entry.terminal_persisted.load(Ordering::Acquire)
            && TurnTerminalOutcome::from_code(self.entry.terminal_winner.load(Ordering::Acquire))
                == Some(TurnTerminalOutcome::Cancelled)
    }
    pub(crate) fn is_cancelled(&self) -> bool {
        self.entry.token.is_cancelled()
    }
    pub(crate) async fn cancelled(&self) {
        self.entry.token.cancelled().await
    }
    pub(crate) fn cancellation_token(&self) -> CancellationToken {
        self.entry.token.clone()
    }
    pub(crate) fn checkpoint(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(anyhow!("turn.cancelled"))
        } else {
            Ok(())
        }
    }
    pub(crate) fn enter_phase(&self, phase: TurnPhase) -> Result<TurnPhaseGuard> {
        self.checkpoint()?;
        self.entry.active_phases.fetch_add(1, Ordering::AcqRel);
        if self.is_cancelled() {
            if self.entry.active_phases.fetch_sub(1, Ordering::AcqRel) == 1 {
                self.entry.phase_notify.notify_waiters();
            }
            return Err(anyhow!("turn.cancelled"));
        }
        Ok(TurnPhaseGuard {
            entry: self.entry.clone(),
            _phase: phase,
        })
    }
    pub(crate) fn try_claim_terminal(&self, outcome: TurnTerminalOutcome) -> bool {
        let won = self
            .entry
            .terminal_winner
            .compare_exchange(0, outcome.code(), Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        if won {
            self.entry.revoke_history();
        }
        won
    }
    pub(crate) fn has_terminal_winner(&self) -> bool {
        self.entry.terminal_winner.load(Ordering::Acquire) != 0
    }
    pub(crate) fn persist_terminal(&self, sequence: u64) -> Result<()> {
        self.registry.persist_terminal(self, sequence)
    }
    pub(crate) fn quarantine(&self) {
        self.registry.quarantine(self);
    }
    pub(crate) fn is_quiescent(&self) -> bool {
        self.entry.active_phases.load(Ordering::Acquire) == 0
    }
    pub(crate) async fn wait_quiescent(&self) {
        while !self.is_quiescent() {
            let notified = self.entry.phase_notify.notified();
            if self.is_quiescent() {
                break;
            }
            notified.await;
        }
    }
    pub(crate) async fn wait_terminal(&self) {
        while !self.entry.terminal_persisted.load(Ordering::Acquire) {
            let notified = self.entry.terminal_notify.notified();
            if self.entry.terminal_persisted.load(Ordering::Acquire) {
                break;
            }
            notified.await;
        }
    }
}

/// Weak references avoid an entry -> grant -> registry -> entry ownership cycle.
/// Registry membership also revokes abandoned/quarantined/replaced contexts.
#[derive(Debug, Clone)]
pub(crate) struct TurnHistoryLease {
    entry: Weak<ActiveTurnEntry>,
    registry: Weak<Mutex<RegistryState>>,
}
impl TurnHistoryLease {
    pub(crate) fn track_references(
        &self,
        references: crate::history::references::HistoryReferenceStore,
    ) -> Result<()> {
        let entry = self
            .entry
            .upgrade()
            .ok_or_else(|| anyhow!("history.turn_expired"))?;
        let mut stores = entry
            .history_references
            .lock()
            .map_err(|_| anyhow!("history.reference_unavailable"))?;
        if !stores.iter().any(|s| s.same_store(&references)) {
            anyhow::ensure!(stores.len() < 8, "history.reference_capacity_exceeded");
            stores.push(references);
        }
        Ok(())
    }
    pub(crate) fn cancellation_token(&self) -> Result<CancellationToken> {
        Ok(self
            .entry
            .upgrade()
            .ok_or_else(|| anyhow!("history.turn_expired"))?
            .token
            .clone())
    }
    pub(crate) fn ensure_context(&self, context: &TurnExecutionContext) -> Result<()> {
        anyhow::ensure!(
            self.entry.ptr_eq(&Arc::downgrade(&context.entry))
                && self
                    .registry
                    .ptr_eq(&Arc::downgrade(&context.registry.state)),
            "history.turn_mismatch"
        );
        Ok(())
    }

    pub(crate) fn validate(&self, owner: &zen_agent_domain::RetrievalOwner) -> Result<()> {
        let entry = self
            .entry
            .upgrade()
            .ok_or_else(|| anyhow!("history.turn_expired"))?;
        let registry = self
            .registry
            .upgrade()
            .ok_or_else(|| anyhow!("history.turn_expired"))?;
        let state = registry
            .lock()
            .map_err(|_| anyhow!("history.turn_unavailable"))?;
        let active = state
            .active_by_turn
            .get(&entry.key)
            .is_some_and(|current| Arc::ptr_eq(current, &entry));
        anyhow::ensure!(
            active
                && !entry.token.is_cancelled()
                && entry.terminal_winner.load(Ordering::Acquire) == 0
                && !entry.quarantined.load(Ordering::Acquire),
            "history.turn_expired"
        );
        anyhow::ensure!(
            entry.key.session_id == owner.session_id.0.to_string()
                && entry.key.turn_id == owner.turn_id
                && entry.task_id == owner.task_id,
            "history.turn_mismatch"
        );
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) enum CancelRegistration {
    Immediate(CancelTurnResult),
    Accepted {
        context: TurnExecutionContext,
        #[allow(dead_code)] // retained for operator snapshots / unit tests
        result: CancelTurnResult,
        request_id: String,
        reason: String,
    },
    DuplicateAccepted {
        context: TurnExecutionContext,
        #[allow(dead_code)] // retained for operator snapshots / unit tests
        result: CancelTurnResult,
        request_id: String,
    },
}
impl CancelRegistration {
    #[allow(dead_code)] // used by unit tests of the cancel registry
    pub(crate) fn result(&self) -> &CancelTurnResult {
        match self {
            Self::Immediate(r)
            | Self::Accepted { result: r, .. }
            | Self::DuplicateAccepted { result: r, .. } => r,
        }
    }
}

impl TurnCancellationRegistry {
    pub(crate) fn new(recent_terminal_capacity: usize) -> Self {
        Self {
            state: Arc::new(Mutex::new(RegistryState {
                active_by_turn: HashMap::new(),
                active_by_session: HashMap::new(),
                recent_terminal: VecDeque::new(),
            })),
            recent_terminal_capacity,
        }
    }
    pub(crate) fn register(&self, key: TurnKey, task_id: String) -> Result<TurnExecutionContext> {
        let mut state = self.state.lock().unwrap();
        self.register_locked(&mut state, key, task_id)
    }

    pub(crate) fn claim_approval_turn(
        &self,
        key: TurnKey,
        recoverable_task: Option<String>,
    ) -> Result<Option<ApprovalTurnGuard>> {
        let mut state = self.state.lock().unwrap();
        let (context, provisional) = if let Some(entry) = state.active_by_turn.get(&key) {
            anyhow::ensure!(
                recoverable_task
                    .as_ref()
                    .is_none_or(|task| task == &entry.task_id),
                "approval.request.conflict"
            );
            let context = TurnExecutionContext {
                entry: entry.clone(),
                registry: self.clone(),
            };
            (context, false)
        } else if let Some(task_id) = recoverable_task {
            anyhow::ensure!(
                !state.recent_terminal.iter().any(|recent| recent.key == key),
                "turn.terminal_lost"
            );
            (self.register_locked(&mut state, key, task_id)?, true)
        } else {
            return Ok(None);
        };
        anyhow::ensure!(
            !context
                .entry
                .resolving_approval
                .swap(true, Ordering::AcqRel),
            "approval.request.conflict"
        );
        Ok(Some(ApprovalTurnGuard {
            context,
            provisional,
        }))
    }

    fn register_locked(
        &self,
        state: &mut RegistryState,
        key: TurnKey,
        task_id: String,
    ) -> Result<TurnExecutionContext> {
        if state.active_by_session.contains_key(&key.session_id) {
            return Err(anyhow!("prompt.turn_busy"));
        }
        let entry = Arc::new(ActiveTurnEntry {
            key: key.clone(),
            task_id,
            token: CancellationToken::new(),
            terminal_winner: AtomicU8::new(0),
            terminal_persisted: AtomicBool::new(false),
            resolving_approval: AtomicBool::new(false),
            active_phases: AtomicUsize::new(0),
            phase_notify: Notify::new(),
            terminal_notify: Notify::new(),
            quarantined: AtomicBool::new(false),
            request_results: Mutex::new(HashMap::new()),
            actor: OnceLock::new(),
            local_workbench: OnceLock::new(),
            interaction: OnceLock::new(),
            interaction_claim: OnceLock::new(),
            interaction_claim_closed: AtomicBool::new(false),
            interaction_approval_replay: Mutex::new(None),
            interaction_model_route: Mutex::new(None),
            prompt_sources: Mutex::default(),
            project_id: OnceLock::new(),
            history_grant: OnceLock::new(),
            web_research_turn: OnceLock::new(),
            delegated_research: OnceLock::new(),
            research_resume: OnceLock::new(),
            research_visible_evidence: Mutex::default(),
            history_references: Mutex::new(Vec::new()),
        });
        state
            .active_by_session
            .insert(key.session_id.clone(), key.clone());
        state.active_by_turn.insert(key, entry.clone());
        Ok(TurnExecutionContext {
            entry,
            registry: self.clone(),
        })
    }
    pub(crate) fn context(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<TurnExecutionContext>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .active_by_turn
            .get(&TurnKey {
                session_id: session_id.to_owned(),
                turn_id: turn_id.to_owned(),
            })
            .cloned()
            .map(|entry| TurnExecutionContext {
                entry,
                registry: self.clone(),
            }))
    }
    pub(crate) fn governance_cancel_input(&self, session_id: &str) -> Option<CancelTurnInput> {
        let state = self.state.lock().unwrap();
        let key = state.active_by_session.get(session_id)?;
        Some(CancelTurnInput {
            session_id: key.session_id.clone(),
            turn_id: key.turn_id.clone(),
            reason: "team.authority_revoked".into(),
            request_id: format!("team-revoke-{}", key.turn_id),
        })
    }
    pub(crate) fn session_cancel_input(
        &self,
        session_id: &str,
        reason: String,
        request_id: String,
    ) -> Option<CancelTurnInput> {
        let state = self.state.lock().unwrap();
        let key = state.active_by_session.get(session_id)?;
        Some(CancelTurnInput {
            session_id: key.session_id.clone(),
            turn_id: key.turn_id.clone(),
            reason,
            request_id,
        })
    }

    pub(crate) fn active_session_ids(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        state.active_by_session.keys().cloned().collect()
    }

    pub(crate) fn active_session_is_executing(&self, session_id: &str) -> bool {
        let state = self.state.lock().unwrap();
        state
            .active_by_session
            .get(session_id)
            .and_then(|key| state.active_by_turn.get(key))
            .is_some_and(|entry| entry.active_phases.load(Ordering::Acquire) > 0)
    }
    pub(crate) fn request_cancel(&self, input: CancelTurnInput) -> Result<CancelRegistration> {
        if input.request_id.is_empty() {
            return Err(anyhow!("session.cancel_turn.request_id_required"));
        }
        if input.request_id.chars().count() > MAX_CANCEL_REQUEST_ID_CHARS {
            return Err(anyhow!("session.cancel_turn.request_id_too_long"));
        }
        Uuid::parse_str(&input.session_id)
            .map_err(|_| anyhow!("session.cancel_turn.invalid_session_id"))?;
        Uuid::parse_str(&input.turn_id)
            .map_err(|_| anyhow!("session.cancel_turn.invalid_turn_id"))?;
        let key = TurnKey {
            session_id: input.session_id.clone(),
            turn_id: input.turn_id.clone(),
        };
        let state = self.state.lock().unwrap();
        if let Some(entry) = state.active_by_turn.get(&key).cloned() {
            // Keep the entry registered until cancellation has won or lost
            // the terminal race against provisional approval rollback.
            let mut results = entry.request_results.lock().unwrap();
            if let Some(result) = results.get(&input.request_id).cloned() {
                drop(results);
                return Ok(CancelRegistration::DuplicateAccepted {
                    context: TurnExecutionContext {
                        entry,
                        registry: self.clone(),
                    },
                    result,
                    request_id: input.request_id,
                });
            }
            if entry
                .terminal_winner
                .compare_exchange(
                    0,
                    TurnTerminalOutcome::Cancelled.code(),
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_err()
            {
                let outcome =
                    TurnTerminalOutcome::from_code(entry.terminal_winner.load(Ordering::Acquire))
                        .unwrap();
                if outcome == TurnTerminalOutcome::Cancelled {
                    return Ok(CancelRegistration::Immediate(CancelTurnResult {
                        session_id: input.session_id,
                        turn_id: input.turn_id,
                        outcome: CancelTurnOutcome::AlreadyCancelling,
                        terminal_state: None,
                        last_event_sequence: 0,
                    }));
                }
                return Ok(CancelRegistration::Immediate(CancelTurnResult {
                    session_id: input.session_id,
                    turn_id: input.turn_id,
                    outcome: CancelTurnOutcome::AlreadyTerminal,
                    terminal_state: Some(outcome.as_str().to_owned()),
                    last_event_sequence: 0,
                }));
            }
            let result = CancelTurnResult {
                session_id: input.session_id,
                turn_id: input.turn_id,
                outcome: CancelTurnOutcome::Accepted,
                terminal_state: None,
                last_event_sequence: 0,
            };
            results.insert(input.request_id.clone(), result.clone());
            drop(results);
            drop(state);
            entry.token.cancel();
            entry.revoke_history();
            let reason: String = input
                .reason
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_CANCEL_REASON_CHARS)
                .collect();
            return Ok(CancelRegistration::Accepted {
                context: TurnExecutionContext {
                    entry,
                    registry: self.clone(),
                },
                result,
                request_id: input.request_id,
                reason,
            });
        }
        if state
            .active_by_turn
            .keys()
            .any(|candidate| candidate.turn_id == input.turn_id)
            || state.recent_terminal.iter().any(|candidate| {
                candidate.key.turn_id == input.turn_id
                    && candidate.key.session_id != input.session_id
            })
        {
            return Err(anyhow!("session.cancel_turn.session_turn_mismatch"));
        }
        if let Some(recent) = state
            .recent_terminal
            .iter()
            .find(|recent| recent.key == key)
        {
            if let Some(result) = recent.request_results.get(&input.request_id) {
                return Ok(CancelRegistration::Immediate(result.clone()));
            }
            return Ok(CancelRegistration::Immediate(CancelTurnResult {
                session_id: input.session_id,
                turn_id: input.turn_id,
                outcome: CancelTurnOutcome::AlreadyTerminal,
                terminal_state: Some(recent.outcome.as_str().to_owned()),
                last_event_sequence: recent.last_event_sequence,
            }));
        }
        Ok(CancelRegistration::Immediate(CancelTurnResult {
            session_id: input.session_id,
            turn_id: input.turn_id,
            outcome: CancelTurnOutcome::NotFound,
            terminal_state: None,
            last_event_sequence: 0,
        }))
    }
    pub(crate) fn persist_terminal(
        &self,
        context: &TurnExecutionContext,
        sequence: u64,
    ) -> Result<()> {
        context.entry.revoke_history();
        let outcome =
            TurnTerminalOutcome::from_code(context.entry.terminal_winner.load(Ordering::Acquire))
                .ok_or_else(|| anyhow!("turn.terminal_unclaimed"))?;
        let mut state = self.state.lock().unwrap();
        state.remove_if_current(context);
        let request_results = context.entry.request_results.lock().unwrap().clone();
        state.recent_terminal.push_back(RecentTerminalEntry {
            key: context.entry.key.clone(),
            outcome,
            last_event_sequence: sequence,
            request_results,
        });
        while state.recent_terminal.len() > self.recent_terminal_capacity {
            state.recent_terminal.pop_front();
        }
        context
            .entry
            .terminal_persisted
            .store(true, Ordering::Release);
        context.entry.terminal_notify.notify_waiters();
        Ok(())
    }
    pub(crate) fn abandon(&self, context: &TurnExecutionContext) {
        let mut state = self.state.lock().unwrap();
        if !context.has_terminal_winner() {
            state.remove_if_current(context);
            drop(state);
            context.entry.revoke_history();
        }
    }

    /// Drop any in-memory active turn for `session_id` so a later `register` can proceed.
    /// Used by operator `InterruptSession` when a turn lock was left behind.
    pub(crate) fn clear_session(&self, session_id: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(key) = state.active_by_session.remove(session_id) {
            if let Some(entry) = state.active_by_turn.remove(&key) {
                entry.token.cancel();
                entry.revoke_history();
            }
        }
    }
    pub(crate) fn complete_cancel(
        &self,
        context: &TurnExecutionContext,
        request_id: &str,
        sequence: u64,
    ) -> Result<CancelTurnResult> {
        let mut result = self.result_for_request(context, request_id)?;
        result.last_event_sequence = sequence;
        result.terminal_state = Some("CANCELLED".to_owned());
        context
            .entry
            .request_results
            .lock()
            .unwrap()
            .insert(request_id.to_owned(), result.clone());
        self.persist_terminal(context, sequence)?;
        Ok(result)
    }
    pub(crate) fn result_for_request(
        &self,
        context: &TurnExecutionContext,
        request_id: &str,
    ) -> Result<CancelTurnResult> {
        context
            .entry
            .request_results
            .lock()
            .unwrap()
            .get(request_id)
            .cloned()
            .ok_or_else(|| anyhow!("session.cancel_turn.request_not_found"))
    }
    pub(crate) fn quarantine(&self, context: &TurnExecutionContext) {
        context.entry.quarantined.store(true, Ordering::Release);
        context.entry.revoke_history();
    }
    pub(crate) fn ensure_session_available(&self, session_id: &str) -> Result<()> {
        let state = self.state.lock().unwrap();
        if state
            .active_by_session
            .get(session_id)
            .and_then(|key| state.active_by_turn.get(key))
            .is_some_and(|entry| entry.quarantined.load(Ordering::Acquire))
        {
            Err(anyhow!("prompt.session_quarantined"))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CancelTurnInput, CancelTurnOutcome};
    use uuid::Uuid;

    fn session_id(value: u128) -> String {
        Uuid::from_u128(value).to_string()
    }
    fn turn_id(value: u128) -> String {
        Uuid::from_u128(10_000 + value).to_string()
    }
    fn task_id(value: u128) -> String {
        Uuid::from_u128(20_000 + value).to_string()
    }
    fn key(turn: u128) -> TurnKey {
        TurnKey {
            session_id: session_id(1),
            turn_id: turn_id(turn),
        }
    }
    fn key_for_session(value: u128) -> TurnKey {
        TurnKey {
            session_id: session_id(value),
            turn_id: turn_id(value),
        }
    }
    fn cancel_input(turn: u128, request_id: &str) -> CancelTurnInput {
        CancelTurnInput {
            session_id: session_id(1),
            turn_id: turn_id(turn),
            reason: "client requested cancellation".to_owned(),
            request_id: request_id.to_owned(),
        }
    }

    #[test]
    fn spawn_requires_the_endpoint_used_by_the_successful_parent_attempt() {
        let registry = TurnCancellationRegistry::new(2);
        let turn = registry.register(key(1), task_id(1)).unwrap();
        let route = zen_agent_ports::ModelRouteDescriptor::from_provider_status(
            "primary",
            "cloud",
            "same-model",
            true,
            true,
            Some(4096),
            std::time::Duration::from_secs(30),
            std::time::Duration::from_secs(30),
        );
        turn.record_interaction_model_route(&route, Some("endpoint-a"));
        assert!(turn.check_spawn_route(&route, Some("endpoint-a")).is_ok());
        assert!(turn.check_spawn_route(&route, Some("endpoint-b")).is_err());
        assert!(turn.check_spawn_route(&route, None).is_err());
        turn.record_interaction_model_route(&route, None);
        assert!(turn.check_spawn_route(&route, None).is_ok());
    }

    #[test]
    fn registry_enforces_one_active_turn_per_session() {
        let registry = TurnCancellationRegistry::new(2);
        let first = registry.register(key(1), task_id(1)).unwrap();
        assert_eq!(first.turn_id(), turn_id(1));
        let error = registry.register(key(2), task_id(2)).unwrap_err();
        assert_eq!(error.to_string(), "prompt.turn_busy");
    }

    #[test]
    fn approval_registration_rolls_back_only_its_own_provisional_turn() {
        let registry = TurnCancellationRegistry::new(2);
        let claim = || registry.claim_approval_turn(key(1), Some(task_id(1)));
        let first = claim().unwrap().unwrap();
        assert!(claim().is_err());
        drop(first);
        assert!(registry.active_session_ids().is_empty());

        let stale = claim().unwrap().unwrap();
        registry.clear_session(&session_id(1));
        let replacement = registry.register(key(1), task_id(1)).unwrap();
        drop(stale);
        let live = claim().unwrap().unwrap();
        assert!(Arc::ptr_eq(&live.context.entry, &replacement.entry));
        drop(live);
        assert!(registry
            .context(&session_id(1), &turn_id(1))
            .unwrap()
            .is_some());
    }

    #[test]
    fn failed_approval_cannot_abandon_a_cancellation_winner() {
        let registry = TurnCancellationRegistry::new(2);
        let claim = registry
            .claim_approval_turn(key(1), Some(task_id(1)))
            .unwrap()
            .unwrap();
        let cancellation = registry.request_cancel(cancel_input(1, "cancel")).unwrap();
        assert_eq!(cancellation.result().outcome, CancelTurnOutcome::Accepted);
        // Cancellation may win just as the failed response starts rollback.
        registry.abandon(&claim.context);
        drop(claim);
        let current = registry
            .context(&session_id(1), &turn_id(1))
            .unwrap()
            .unwrap();
        assert!(current.is_cancelled());
        registry.complete_cancel(&current, "cancel", 11).unwrap();
        assert!(registry
            .claim_approval_turn(key(1), Some(task_id(1)))
            .is_err());
    }

    #[test]
    fn delayed_approval_terminal_cannot_release_a_replacement_turn() {
        let registry = TurnCancellationRegistry::new(2);
        let stale = registry.register(key(1), task_id(1)).unwrap();
        assert!(stale.try_claim_terminal(TurnTerminalOutcome::Failed));
        registry.clear_session(&session_id(1));
        let replacement = registry.register(key(2), task_id(2)).unwrap();
        stale.persist_terminal(11).unwrap();
        assert_eq!(
            registry.active_session_ids(),
            vec![replacement.session_id()]
        );
        assert!(registry.register(key(3), task_id(3)).is_err());
    }

    #[test]
    fn clear_session_allows_register_after_turn_busy() {
        let registry = TurnCancellationRegistry::new(2);
        let _first = registry.register(key(1), task_id(1)).unwrap();
        let error = registry.register(key(2), task_id(2)).unwrap_err();
        assert_eq!(error.to_string(), "prompt.turn_busy");
        registry.clear_session(&session_id(1));
        let second = registry.register(key(3), task_id(3)).unwrap();
        assert_eq!(second.turn_id(), turn_id(3));
    }

    #[tokio::test]
    async fn active_session_is_executing_tracks_active_phase() {
        let registry = TurnCancellationRegistry::new(4);
        let context = registry.register(key(1), task_id(1)).unwrap();
        assert!(!registry.active_session_is_executing(&session_id(1)));
        let phase = context.enter_phase(TurnPhase::Model).unwrap();
        assert!(registry.active_session_is_executing(&session_id(1)));
        drop(phase);
        assert!(!registry.active_session_is_executing(&session_id(1)));
    }

    #[tokio::test]
    async fn duplicate_cancel_request_is_stable_and_second_request_is_already_cancelling() {
        let registry = TurnCancellationRegistry::new(4);
        registry.register(key(1), task_id(1)).unwrap();
        let accepted = registry
            .request_cancel(cancel_input(1, "request-a"))
            .unwrap();
        let duplicate = registry
            .request_cancel(cancel_input(1, "request-a"))
            .unwrap();
        let second = registry
            .request_cancel(cancel_input(1, "request-b"))
            .unwrap();
        assert_eq!(accepted.result().outcome, CancelTurnOutcome::Accepted);
        assert_eq!(duplicate.result(), accepted.result());
        assert_eq!(
            second.result().outcome,
            CancelTurnOutcome::AlreadyCancelling
        );
    }

    #[test]
    fn wrong_session_binding_does_not_cancel_the_real_turn() {
        let registry = TurnCancellationRegistry::new(4);
        let context = registry.register(key(1), task_id(1)).unwrap();
        let mut input = cancel_input(1, "request-a");
        input.session_id = session_id(2);
        let error = registry.request_cancel(input).unwrap_err();
        assert_eq!(
            error.to_string(),
            "session.cancel_turn.session_turn_mismatch"
        );
        assert!(!context.is_cancelled());
    }

    #[tokio::test]
    async fn phase_guard_delays_quiescence_until_drop() {
        let registry = TurnCancellationRegistry::new(4);
        let context = registry.register(key(1), task_id(1)).unwrap();
        let guard = context.enter_phase(TurnPhase::Model).unwrap();
        registry
            .request_cancel(cancel_input(1, "request-a"))
            .unwrap();
        assert!(!context.is_quiescent());
        drop(guard);
        context.wait_quiescent().await;
        assert!(context.is_quiescent());
    }

    #[test]
    fn terminal_cache_is_bounded_and_preserves_late_cancel_metadata() {
        let registry = TurnCancellationRegistry::new(1);
        let first = registry.register(key(1), task_id(1)).unwrap();
        assert!(first.try_claim_terminal(TurnTerminalOutcome::Completed));
        registry.persist_terminal(&first, 9).unwrap();
        let late = registry.request_cancel(cancel_input(1, "late-a")).unwrap();
        assert_eq!(late.result().outcome, CancelTurnOutcome::AlreadyTerminal);
        assert_eq!(late.result().terminal_state.as_deref(), Some("COMPLETED"));
        assert_eq!(late.result().last_event_sequence, 9);
        let second = registry.register(key_for_session(2), task_id(2)).unwrap();
        assert!(second.try_claim_terminal(TurnTerminalOutcome::Failed));
        registry.persist_terminal(&second, 11).unwrap();
        assert_eq!(
            registry
                .request_cancel(cancel_input(1, "late-b"))
                .unwrap()
                .result()
                .outcome,
            CancelTurnOutcome::NotFound
        );
    }

    #[test]
    fn cancel_input_bounds_request_id_and_sanitizes_reason() {
        let registry = TurnCancellationRegistry::new(4);
        registry.register(key(1), task_id(1)).unwrap();
        let mut empty = cancel_input(1, "");
        assert_eq!(
            registry
                .request_cancel(empty.clone())
                .unwrap_err()
                .to_string(),
            "session.cancel_turn.request_id_required"
        );
        empty.request_id = "x".repeat(129);
        assert_eq!(
            registry.request_cancel(empty).unwrap_err().to_string(),
            "session.cancel_turn.request_id_too_long"
        );
        let mut bounded = cancel_input(1, "request-a");
        bounded.reason = format!("cancel\n{}", "z".repeat(300));
        let CancelRegistration::Accepted { reason, .. } = registry.request_cancel(bounded).unwrap()
        else {
            panic!("expected accepted")
        };
        assert!(!reason.contains('\n'));
        assert_eq!(reason.chars().count(), 256);
    }

    #[tokio::test]
    async fn turn_context_binds_local_workbench_provenance_from_trusted_ingress() {
        let registry = TurnCancellationRegistry::new(4);
        let context = registry.register(key(1), task_id(1)).unwrap();
        let verifier =
            crate::session::api::LocalWorkbenchTokenVerifier::new("provenance-token").unwrap();
        let proof = verifier.verify_bearer("provenance-token").unwrap();
        let ingress = crate::session::api::TrustedIngressContext::local_workbench(
            "127.0.0.1:50051".parse().unwrap(),
            "127.0.0.1:50052".parse().unwrap(),
            proof,
        )
        .unwrap();
        let now = time::OffsetDateTime::now_utc();
        let session = zen_agent_domain::SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: zen_agent_domain::SessionId(Uuid::parse_str(&key(1).session_id).unwrap()),
            workspace_id: "workspace-1".to_owned(),
            authorization_root: "/workspace".into(),
            working_directory: "/workspace".into(),
            lifecycle_state: zen_agent_domain::SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        };
        assert!(!context.is_local_workbench());
        context.bind_history_ingress(&session, &ingress).await;
        assert!(context.is_local_workbench());

        let control = registry.register(key_for_session(2), task_id(2)).unwrap();
        let plain = crate::session::api::TrustedIngressContext::local_loopback_control_plane(
            "127.0.0.1:50051".parse().unwrap(),
            Some("127.0.0.1:50052".parse().unwrap()),
        )
        .unwrap();
        let mut session_two = session.clone();
        session_two.session_id =
            zen_agent_domain::SessionId(Uuid::parse_str(&key_for_session(2).session_id).unwrap());
        control.bind_history_ingress(&session_two, &plain).await;
        assert!(!control.is_local_workbench());
    }

    #[test]
    fn clear_session_cancels_registered_context_token() {
        let registry = TurnCancellationRegistry::new(4);
        let context = registry.register(key(1), task_id(1)).unwrap();
        assert!(!context.is_cancelled());
        registry.clear_session(&key(1).session_id);
        assert!(
            context.is_cancelled(),
            "clear_session must cancel in-flight token even when active_phases == 0"
        );
        assert!(context.checkpoint().is_err());
    }
}
