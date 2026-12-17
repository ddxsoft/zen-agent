//! Managed asynchronous long-running program handles (v0.30.2 spec §2).
//!
//! `ProgramAsyncRunManager` owns the background execution pool behind one
//! `native.program.run` call whose effective `wait_secs` expired before the
//! child finished. It owns exactly the state a synchronous dispatch keeps on its
//! stack frame: the `STARTED -> RUNNING` promotion, the write-lock guard, the
//! progress ring buffer, and a cancellation token that is independent of the
//! calling turn.
//!
//! Invariants:
//!
//! * handles are owned by exactly one `(workspace_id, session_id)`; any other
//!   caller observing the same handle id gets `program.handle_not_found`, so the
//!   error cannot be used to probe for another session's handles;
//! * **only live (incomplete) handles count against the session quota** and the
//!   quota is reserved *before* anything is spawned, so a rejected fifth write
//!   never starts a paid child;
//! * a run finishing inside the wait window never registers a handle and is
//!   never promoted to `RUNNING`;
//! * a completed handle is retained as a bounded tombstone
//!   ([`MAX_COMPLETED_HANDLES_PER_SESSION`], oldest evicted lazily) so a late
//!   `poll` still reads the terminal result idempotently;
//! * a task that panics or is aborted leaves an `abandoned` completion: `poll`
//!   closes the ledger row as `outcome_unknown`, frees the quota, and fails with
//!   `program.async_handle_lost` instead of reporting an eternal `Running`;
//! * `cancel` only signals; it never removes the entry, and it reports
//!   `interrupted` only when the run's own terminal outcome is `interrupted`;
//! * the write-lock guard and observer guard are moved into the spawned task and
//!   released only after the future (which closes the ledger row) returned;
//! * the execution observes the handle token only: ending the calling turn must
//!   never interrupt a background handle.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as StdMutex,
    },
    time::{Duration, Instant},
};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    ApprovalRequestState, ExecutionOrigin, ProgramAsyncWakeupMode, ProgramOutcome,
    SessionAuthorityRestriction, SessionId, SessionLifecycleState, TaskLifecycleState,
};
use zen_agent_ports::{
    LegacyApprovalHistoryReader, MarkProgramRunFinished, MarkProgramRunRunning,
    ProgramRunStorePort, SessionStorePort, TaskStorePort, TurnInteractionStorePort,
};

use crate::app::program_run_recovery::ProgramWriteLockGuard;

/// A single session may keep at most this many live (incomplete) background
/// handles.
pub(crate) const MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION: usize = 4;
/// Default `native.program.poll` wait when the model omits `wait_secs`.
pub(crate) const DEFAULT_POLL_WAIT_SECS: u64 = 10;
/// Hard ceiling for one `native.program.poll` call.
pub(crate) const MAX_POLL_WAIT_SECS: u64 = 30;
/// Minimum spacing between back-to-back `wait_secs = 0` polls, so a model busy
/// loop cannot spin the runtime.
pub(crate) const MIN_POLL_ZERO_INTERVAL_MS: u64 = 1000;
/// Newest redacted `stderr` progress lines exposed to `native.program.poll`.
pub(crate) const MAX_PROGRESS_TAIL_LINES: usize = 20;
/// Completed-but-unpolled handles retained per session so a late `poll` can
/// still read the terminal result. Oldest tombstones are evicted lazily.
pub(crate) const MAX_COMPLETED_HANDLES_PER_SESSION: usize = 8;
/// Bounded per-session FIFO of undelivered terminal wakeup notices.
pub(crate) const MAX_PENDING_WAKEUPS_PER_SESSION: usize = 16;

/// Sanitized terminal wakeup notice queued for the next user turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsyncWakeupNotice {
    pub run_id: String,
    pub handle_id: String,
    pub program_id: String,
    pub subcommand: String,
    pub outcome: String,
    pub has_stop_directive: bool,
    pub summary_digest: String,
    pub recorded_at: String,
}

impl AsyncWakeupNotice {
    pub(crate) fn new(
        run_id: &str,
        handle_id: &str,
        program_id: &str,
        subcommand: &str,
        outcome: ProgramOutcome,
        has_stop_directive: bool,
        recorded_at: String,
    ) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"zen-agent/program-wakeup-summary/v1\0");
        for part in [
            run_id,
            handle_id,
            program_id,
            subcommand,
            outcome.as_str(),
            if has_stop_directive { "stop" } else { "continue" },
        ] {
            hasher.update(part.as_bytes());
            hasher.update(b"\0");
        }
        Self {
            run_id: run_id.to_owned(),
            handle_id: handle_id.to_owned(),
            program_id: program_id.to_owned(),
            subcommand: subcommand.to_owned(),
            outcome: outcome.as_str().to_owned(),
            has_stop_directive,
            summary_digest: format!("sha256:{:x}", hasher.finalize()),
            recorded_at,
        }
    }
}

/// Why an `auto_resume` wakeup was downgraded to `notify_only`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoResumeSuppressionReason {
    NotifyOnly,
    SessionIneligible,
    StopDirectiveActive,
    SessionBusyOrPendingApproval,
    BudgetExhausted,
}

impl AutoResumeSuppressionReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::NotifyOnly => "wakeup.notify_only",
            Self::SessionIneligible => "wakeup.session_ineligible",
            Self::StopDirectiveActive => "wakeup.stop_directive_active",
            Self::SessionBusyOrPendingApproval => "wakeup.session_busy_or_pending_approval",
            Self::BudgetExhausted => "wakeup.budget_exhausted",
        }
    }
}

/// Inputs to the fail-closed `auto_resume` gate matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AutoResumeGateInput {
    pub wakeup_mode: ProgramAsyncWakeupMode,
    pub workspace_id: String,
    pub session_id: String,
    pub run_id: String,
    pub max_auto_resume_per_session: u32,
    pub session_eligible: bool,
    pub outcome: ProgramOutcome,
    pub has_stop_directive: bool,
    pub session_busy_or_pending_approval: bool,
}

/// Result of evaluating the `auto_resume` gate matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoResumeGateDecision {
    Allow,
    Suppress { reason: AutoResumeSuppressionReason },
}

/// One controlled resume request handed to a registered auto-resume hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramAutoResumeRequest {
    pub workspace_id: String,
    pub session_id: String,
    pub notice: AsyncWakeupNotice,
}

/// Asynchronous delivery hook for one controlled auto-resume turn. The hook
/// must return `Ok(())` only after the resume turn was actually admitted.
#[async_trait::async_trait]
pub trait ProgramAutoResumeHook: Send + Sync {
    async fn deliver(&self, request: ProgramAutoResumeRequest) -> Result<()>;
}

/// Adapter turning a synchronous test/embedder callback into a hook.
#[cfg(any(test, feature = "test-support"))]
pub struct ClosureProgramAutoResumeHook {
    handler: Arc<dyn Fn(ProgramAutoResumeRequest) -> Result<()> + Send + Sync>,
}

#[cfg(any(test, feature = "test-support"))]
impl ClosureProgramAutoResumeHook {
    pub fn new(handler: Arc<dyn Fn(ProgramAutoResumeRequest) -> Result<()> + Send + Sync>) -> Self {
        Self { handler }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[async_trait::async_trait]
impl ProgramAutoResumeHook for ClosureProgramAutoResumeHook {
    async fn deliver(&self, request: ProgramAutoResumeRequest) -> Result<()> {
        (self.handler)(request)
    }
}

/// Snapshot of session eligibility / occupancy for wakeup gate evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ProgramWakeupProbeSnapshot {
    pub session_eligible: bool,
    pub session_busy_or_pending_approval: bool,
}

/// Read-only probes needed to evaluate session eligibility and occupancy gates.
pub(crate) struct ProgramWakeupProbe {
    pub sessions: Arc<dyn SessionStorePort>,
    pub approval_requests: Arc<dyn LegacyApprovalHistoryReader>,
    pub tasks: Arc<dyn TaskStorePort>,
    pub interactions: Arc<dyn TurnInteractionStorePort>,
    pub plan_mode_default: bool,
    pub team_enforced: bool,
}

impl ProgramWakeupProbe {
    pub(crate) async fn snapshot(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> ProgramWakeupProbeSnapshot {
        let Ok(session_uuid) = uuid::Uuid::parse_str(session_id) else {
            return ProgramWakeupProbeSnapshot {
                session_eligible: false,
                session_busy_or_pending_approval: true,
            };
        };
        let session_id = SessionId(session_uuid);
        let session_eligible = if self.team_enforced {
            false
        } else {
            match self.sessions.get_session(&session_id).await {
                Ok(Some(session))
                    if session.workspace_id == workspace_id
                        && session.lifecycle_state == SessionLifecycleState::Idle =>
                {
                    let origin_ok = matches!(
                        self.sessions.session_authority_restriction(&session_id).await,
                        Ok(SessionAuthorityRestriction::LocalCapable
                            | SessionAuthorityRestriction::Restricted(
                                ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
                            ))
                    );
                    let plan_mode = self
                        .interactions
                        .plan_mode(&session_id, self.plan_mode_default)
                        .await
                        .unwrap_or(true);
                    origin_ok && !plan_mode
                }
                _ => false,
            }
        };
        let latest_approval = self
            .approval_requests
            .get_latest_approval_for_session(&session_id)
            .await;
        let pending_approval = match &latest_approval {
            Ok(Some(record)) => record.approval_state == ApprovalRequestState::Pending,
            Ok(None) => false,
            Err(_) => true,
        };
        let active_task = match self.tasks.list_session_tasks(&session_id).await {
            Ok(tasks) => tasks.iter().any(|task| {
                matches!(
                    task.lifecycle_state,
                    TaskLifecycleState::Queued
                        | TaskLifecycleState::Planned
                        | TaskLifecycleState::Executing
                        | TaskLifecycleState::WaitingTool
                        | TaskLifecycleState::WaitingApproval
                        | TaskLifecycleState::WaitingInteraction
                )
            }),
            Err(_) => true,
        };
        ProgramWakeupProbeSnapshot {
            session_eligible,
            session_busy_or_pending_approval: pending_approval || active_task,
        }
    }
}

/// Renders drained wakeup notices as an untrusted external context block.
pub(crate) fn render_wakeup_notices_context(notices: &[AsyncWakeupNotice]) -> Option<String> {
    if notices.is_empty() {
        return None;
    }
    Some(
        serde_json::json!({
            "contract_kind": "program_wakeup_summary/v1",
            "content_trust": "untrusted_external_tool_output",
            "wakeup_notices": notices,
        })
        .to_string(),
    )
}
/// Grace period granted to a cancelled background run before `cancel` reports
/// `program.async_cancel_timeout` (the handle and quota are kept).
const CANCEL_GRACE: Duration = Duration::from_secs(5);
/// Short window granted to a run whose `RUNNING` promotion failed, so a run that
/// is already finishing can hand back its real result instead of an orphan
/// handle.
const PROMOTION_FAILURE_SETTLE: Duration = Duration::from_millis(250);

/// Everything the manager needs to promote one admitted run to a background
/// handle. Owned so the spawned task is `'static`.
pub(crate) struct ProgramAsyncRunSpec {
    pub workspace_id: String,
    pub session_id: String,
    pub program_id: String,
    pub run_id: String,
    /// Handle id generated by the continuation, so the `program.run.started`
    /// audit event can carry it before the run is promoted.
    pub handle_id: String,
    /// Real start instant of the child execution; `poll` reports elapsed from
    /// here rather than from the promotion.
    pub started_at: Instant,
    pub timeout: Duration,
    pub store: Option<Arc<dyn ProgramRunStorePort>>,
    /// Write scope held by the background execution until it closes the ledger.
    pub write_lock: Option<ProgramWriteLockGuard>,
    /// Progress/interrupt observer registration owned by the background task.
    pub observer: Option<zen_agent_adapters::ProgramExecutionObserverGuard>,
    /// Newest redacted progress lines, written by the continuation's forwarder.
    pub progress: Arc<StdMutex<VecDeque<String>>>,
    /// Set once the submit path commits to promotion, so a run that finishes
    /// after the wait window (even before handle registration) still wakes up,
    /// while a run that finished inside the foreground window never does.
    pub promoted_marker: Arc<AtomicBool>,
}

/// Result of one `submit_or_promote` call.
#[derive(Debug)]
pub(crate) enum AsyncProgramSubmitOutcome {
    /// The run finished inside the wait window; no handle was registered.
    Finished(String),
    /// The run outlived the wait window and is now a live background handle.
    Running { handle_id: String, run_id: String },
}

/// Result of one `poll_handle` call.
#[derive(Debug)]
pub(crate) enum AsyncProgramPollResult {
    Running {
        handle_id: String,
        run_id: String,
        elapsed_ms: u64,
        progress_tail: Vec<String>,
        throttled: bool,
    },
    Finished { result_json: String },
}

/// One terminal handle in a `poll_handles_wait_any` snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AsyncProgramPollCompletedHandle {
    pub handle_id: String,
    pub run_id: String,
    pub result_json: Option<String>,
    pub error: Option<String>,
}

/// One still-running handle in a `poll_handles_wait_any` snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AsyncProgramPollRunningHandle {
    pub handle_id: String,
    pub run_id: String,
    pub elapsed_ms: u64,
    pub progress_tail: Vec<String>,
    pub throttled: bool,
}

/// Snapshot returned by one `poll_handles_wait_any` call.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct AsyncProgramPollBatchSnapshot {
    pub completed: Vec<AsyncProgramPollCompletedHandle>,
    pub running: Vec<AsyncProgramPollRunningHandle>,
}

/// Outcome of one `cancel_handle` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AsyncProgramCancelOutcome {
    /// The run's own terminal outcome is `interrupted` (this cancel, an earlier
    /// one, or the sandbox wall clock produced it).
    Interrupted,
    /// The run reached a different terminal state; the terminal projection is
    /// handed back when one exists.
    AlreadyFinished { result_json: Option<String> },
}

/// Terminal result published by the background task.
///
/// Errors are stored as strings so a retained tombstone can be read
/// idempotently (an `anyhow::Error` is not cloneable).
#[derive(Default)]
struct HandleCompletion {
    slot: StdMutex<Option<Result<String, String>>>,
    abandoned: AtomicBool,
    completed_at: StdMutex<Option<Instant>>,
}

impl HandleCompletion {
    fn complete(&self, result: Result<String>) {
        let stored = result.map_err(|error| format!("{error:#}"));
        *self
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(stored);
        *self
            .completed_at
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
    }

    fn peek(&self) -> Option<Result<String, String>> {
        self.slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn is_complete(&self) -> bool {
        self.slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }

    fn is_abandoned(&self) -> bool {
        self.abandoned.load(Ordering::SeqCst)
    }

    fn mark_abandoned(&self) {
        self.abandoned.store(true, Ordering::SeqCst);
    }

    fn completed_at(&self) -> Option<Instant> {
        *self
            .completed_at
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Runs when the spawned task ends. A task that panics or is aborted drops this
/// guard before publishing a completion: mark the handle abandoned and wake any
/// waiter so `poll` can close the run instead of hanging forever.
struct CompletionGuard {
    completion: Arc<HandleCompletion>,
    done_tx: watch::Sender<bool>,
}

impl Drop for CompletionGuard {
    fn drop(&mut self) {
        if !self.completion.is_complete() {
            self.completion.mark_abandoned();
            let _ = self.done_tx.send(true);
        }
    }
}

/// One live background handle.
struct HandleEntry {
    handle_id: String,
    workspace_id: String,
    session_id: String,
    #[allow(dead_code)]
    program_id: String,
    run_id: String,
    started_at: Instant,
    timeout: Duration,
    cancel: CancellationToken,
    done_tx: watch::Sender<bool>,
    completion: Arc<HandleCompletion>,
    progress: Arc<StdMutex<VecDeque<String>>>,
    last_zero_poll_at: Option<Instant>,
    store: Option<Arc<dyn ProgramRunStorePort>>,
    /// Kept so cancellation can wait for the task and so a vanished task is
    /// observable.
    join: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
struct WakeupState {
    pending: HashMap<(String, String), VecDeque<AsyncWakeupNotice>>,
    dropped: HashMap<(String, String), u64>,
    auto_resume_counts: HashMap<(String, String), usize>,
    auto_resumed_runs: HashSet<String>,
    terminal_runs: HashSet<String>,
}

#[derive(Default)]
struct ManagerState {
    handles: HashMap<String, HandleEntry>,
    /// Submissions between the quota pre-check and the promotion decision.
    /// Counting them prevents concurrent submissions from over-booking a slot.
    reservations: HashMap<(String, String), usize>,
    wakeups: WakeupState,
}

trait SlotReservation {
    fn mark_committed(&mut self);
}

/// Counts a pre-spawn quota slot held via a borrowed manager reference.
#[cfg(test)]
struct Reservation<'a> {
    manager: &'a ProgramAsyncRunManager,
    key: (String, String),
    released: bool,
}

#[cfg(test)]
impl SlotReservation for Reservation<'_> {
    fn mark_committed(&mut self) {
        self.released = true;
    }
}

#[cfg(test)]
impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if !self.released {
            let mut state = self.manager.lock_state();
            release_reservation(&mut state, &self.key);
        }
    }
}

/// Owned pre-spawn quota slot acquired before inserting a `STARTED` ledger row,
/// so an `async_limit_exceeded` rejection never creates a phantom ledger row.
pub(crate) struct AsyncSlotReservation {
    manager: Arc<ProgramAsyncRunManager>,
    key: (String, String),
    released: bool,
}

impl SlotReservation for AsyncSlotReservation {
    fn mark_committed(&mut self) {
        self.released = true;
    }
}

impl Drop for AsyncSlotReservation {
    fn drop(&mut self) {
        if !self.released {
            let mut state = self.manager.lock_state();
            release_reservation(&mut state, &self.key);
        }
    }
}

/// One poll observation, decided under the pool lock but acted on outside it.
enum PollSnapshot {
    Lost,
    Terminal(Result<String, String>),
    Running {
        elapsed_ms: u64,
        progress_tail: Vec<String>,
    },
}

/// One handle observation in a batch poll snapshot.
enum BatchPollRow {
    Terminal {
        handle_id: String,
        run_id: String,
        result: std::result::Result<String, String>,
    },
    Lost {
        handle_id: String,
        run_id: String,
        started_at: Instant,
    },
    Running {
        handle_id: String,
        run_id: String,
        elapsed_ms: u64,
        progress_tail: Vec<String>,
    },
}

/// Process-wide pool of managed asynchronous program handles.
pub(crate) struct ProgramAsyncRunManager {
    /// Deliberately a `std` mutex: every critical section is synchronous, and it
    /// lets a reservation release itself in `Drop` without blocking a runtime
    /// thread.
    state: StdMutex<ManagerState>,
    auto_resume_hook: StdMutex<Option<Arc<dyn ProgramAutoResumeHook>>>,
}

impl Default for ProgramAsyncRunManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ProgramAsyncRunManager {
    pub(crate) fn new() -> Self {
        Self {
            state: StdMutex::new(ManagerState::default()),
            auto_resume_hook: StdMutex::new(None),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_auto_resume_hook(&self, hook: Arc<dyn ProgramAutoResumeHook>) {
        *self
            .auto_resume_hook
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(hook);
    }

    /// Installs the hook only when none is present, so a cloned app wrapper can
    /// never replace the canonical hook with a short-lived weak reference.
    pub(crate) fn set_auto_resume_hook_if_absent(
        &self,
        hook: Arc<dyn ProgramAutoResumeHook>,
    ) {
        let mut slot = self
            .auto_resume_hook
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            *slot = Some(hook);
        }
    }

    fn has_auto_resume_hook(&self) -> bool {
        self.auto_resume_hook
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }

    pub(crate) async fn deliver_auto_resume(
        &self,
        request: ProgramAutoResumeRequest,
    ) -> Result<()> {
        let hook = self
            .auto_resume_hook
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .ok_or_else(|| anyhow!("program.wakeup_hook_unavailable"))?;
        hook.deliver(request).await
    }

    /// Releases an auto-resume budget/idempotency reservation when delivery
    /// failed, so the wakeup can downgrade into the notify-only queue and the
    /// session budget is not consumed by an undelivered turn.
    pub(crate) fn rollback_auto_resume_reservation(
        &self,
        workspace_id: &str,
        session_id: &str,
        run_id: &str,
    ) {
        let mut state = self.lock_state();
        if state.wakeups.auto_resumed_runs.remove(run_id) {
            let key = (workspace_id.to_owned(), session_id.to_owned());
            if let Some(count) = state.wakeups.auto_resume_counts.get_mut(&key) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    state.wakeups.auto_resume_counts.remove(&key);
                }
            }
        }
    }

    /// Marks a terminal run as handled exactly once; duplicate terminal reports
    /// return `false` and must not re-trigger wakeup delivery or auditing.
    pub(crate) fn register_terminal_wakeup_once(&self, run_id: &str) -> bool {
        let mut state = self.lock_state();
        state.wakeups.terminal_runs.insert(run_id.to_owned())
    }

    /// Evaluates the fail-closed `auto_resume` gate matrix. On `Allow` the
    /// per-session budget and per-run idempotency slot are reserved atomically.
    pub(crate) fn evaluate_auto_resume_gate(
        &self,
        input: AutoResumeGateInput,
    ) -> AutoResumeGateDecision {
        if input.wakeup_mode != ProgramAsyncWakeupMode::AutoResume {
            return AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::NotifyOnly,
            };
        }
        if !input.session_eligible || !self.has_auto_resume_hook() {
            return AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::SessionIneligible,
            };
        }
        if input.has_stop_directive
            || matches!(
                input.outcome,
                ProgramOutcome::OutcomeUnknown
                    | ProgramOutcome::ApprovalRequired
                    | ProgramOutcome::Conflict
                    | ProgramOutcome::Interrupted
            )
        {
            return AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::StopDirectiveActive,
            };
        }
        if input.session_busy_or_pending_approval {
            return AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::SessionBusyOrPendingApproval,
            };
        }
        let mut state = self.lock_state();
        if state.wakeups.auto_resumed_runs.contains(&input.run_id) {
            return AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::BudgetExhausted,
            };
        }
        let key = (input.workspace_id.clone(), input.session_id.clone());
        let count = state
            .wakeups
            .auto_resume_counts
            .get(&key)
            .copied()
            .unwrap_or(0);
        if count >= input.max_auto_resume_per_session as usize {
            return AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::BudgetExhausted,
            };
        }
        state
            .wakeups
            .auto_resumed_runs
            .insert(input.run_id.clone());
        *state.wakeups.auto_resume_counts.entry(key).or_insert(0) += 1;
        AutoResumeGateDecision::Allow
    }

    /// Pushes one notice into the bounded per-session FIFO, evicting the oldest
    /// entry (and counting the drop) when full.
    pub(crate) fn enqueue_pending_wakeup(
        &self,
        workspace_id: &str,
        session_id: &str,
        notice: AsyncWakeupNotice,
    ) {
        let mut state = self.lock_state();
        let key = (workspace_id.to_owned(), session_id.to_owned());
        let mut evicted = 0u64;
        {
            let queue = state.wakeups.pending.entry(key.clone()).or_default();
            queue.push_back(notice);
            while queue.len() > MAX_PENDING_WAKEUPS_PER_SESSION {
                queue.pop_front();
                evicted += 1;
            }
        }
        if evicted > 0 {
            *state.wakeups.dropped.entry(key).or_insert(0) += evicted;
        }
    }

    /// Drains and clears every pending wakeup notice for the session.
    pub(crate) fn drain_pending_wakeups(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> Vec<AsyncWakeupNotice> {
        let mut state = self.lock_state();
        state
            .wakeups
            .pending
            .remove(&(workspace_id.to_owned(), session_id.to_owned()))
            .map(|queue| queue.into_iter().collect())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn dropped_wakeup_count(&self, workspace_id: &str, session_id: &str) -> u64 {
        self.lock_state()
            .wakeups
            .dropped
            .get(&(workspace_id.to_owned(), session_id.to_owned()))
            .copied()
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub(crate) fn pending_wakeup_count(&self, workspace_id: &str, session_id: &str) -> usize {
        self.lock_state()
            .wakeups
            .pending
            .get(&(workspace_id.to_owned(), session_id.to_owned()))
            .map_or(0, VecDeque::len)
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, ManagerState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn reserve_slot_inner(&self, key: &(String, String)) -> Result<()> {
        let mut state = self.lock_state();
        evict_completed_tombstones(&mut state, key);
        let in_use = live_handles(&state, key) + reserved_slots(&state, key);
        if in_use >= MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION {
            return Err(anyhow!("program.async_limit_exceeded"));
        }
        *state.reservations.entry(key.clone()).or_insert(0) += 1;
        Ok(())
    }

    /// Reserves one session async handle quota slot before any ledger `STARTED`
    /// row is persisted. Dropping the guard releases the slot automatically.
    pub(crate) fn try_reserve_slot(
        self: &Arc<Self>,
        workspace_id: &str,
        session_id: &str,
    ) -> Result<AsyncSlotReservation> {
        let key = (workspace_id.to_owned(), session_id.to_owned());
        self.reserve_slot_inner(&key)?;
        Ok(AsyncSlotReservation {
            manager: Arc::clone(self),
            key,
            released: false,
        })
    }

    /// Spawns a background execution using a caller-owned slot reservation
    /// acquired prior to `insert_started`.
    pub(crate) async fn submit_or_promote_reserved<F>(
        &self,
        mut reservation: AsyncSlotReservation,
        spec: ProgramAsyncRunSpec,
        wait_secs: u64,
        make_future: F,
    ) -> Result<AsyncProgramSubmitOutcome>
    where
        F: FnOnce(CancellationToken) -> Pin<Box<dyn Future<Output = Result<String>> + Send>>
            + Send
            + 'static,
    {
        self.submit_with_reservation(&mut reservation, spec, wait_secs, make_future)
            .await
    }

    /// Spawns the background execution and either returns its terminal result
    /// (finished inside `wait_secs`) or promotes it to a durable `RUNNING`
    /// handle.
    #[cfg(test)]
    pub(crate) async fn submit_or_promote<F>(
        &self,
        spec: ProgramAsyncRunSpec,
        wait_secs: u64,
        make_future: F,
    ) -> Result<AsyncProgramSubmitOutcome>
    where
        F: FnOnce(CancellationToken) -> Pin<Box<dyn Future<Output = Result<String>> + Send>>
            + Send
            + 'static,
    {
        let key = (spec.workspace_id.clone(), spec.session_id.clone());
        self.reserve_slot_inner(&key)?;
        let mut reservation = Reservation {
            manager: self,
            key,
            released: false,
        };
        self.submit_with_reservation(&mut reservation, spec, wait_secs, make_future)
            .await
    }

    async fn submit_with_reservation<R, F>(
        &self,
        reservation: &mut R,
        spec: ProgramAsyncRunSpec,
        wait_secs: u64,
        make_future: F,
    ) -> Result<AsyncProgramSubmitOutcome>
    where
        R: SlotReservation,
        F: FnOnce(CancellationToken) -> Pin<Box<dyn Future<Output = Result<String>> + Send>>
            + Send
            + 'static,
    {
        let ProgramAsyncRunSpec {
            workspace_id,
            session_id,
            program_id,
            run_id,
            handle_id,
            started_at,
            timeout,
            store,
            write_lock,
            observer,
            progress,
            promoted_marker,
        } = spec;
        let key = (workspace_id.clone(), session_id.clone());

        let token = CancellationToken::new();
        let completion = Arc::new(HandleCompletion::default());
        let (done_tx, done_rx) = watch::channel(false);
        let future = make_future(token.clone());
        let task_completion = completion.clone();
        let task_done_tx = done_tx.clone();
        let join = tokio::spawn(async move {
            // Declared first so it drops last on the normal path (after the
            // completion is published); it is the only writer of `abandoned`.
            let _guard = CompletionGuard {
                completion: task_completion.clone(),
                done_tx: task_done_tx.clone(),
            };
            let result = future.await;
            // The future closes the ledger row (`mark_finished` + prior-link
            // backfill) before returning; releasing the guards here is therefore
            // still "after mark_finished", and publishing completion afterwards
            // means a poller can never observe a released lock as still held.
            drop(write_lock);
            drop(observer);
            task_completion.complete(result);
            let _ = task_done_tx.send(true);
        });

        let completed_in_window = {
            let mut rx = done_rx.clone();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(wait_secs)) => false,
                _ = wait_until_done(&mut rx) => true,
            }
        };
        if completed_in_window {
            if let Some(result) = completion.peek() {
                return match result {
                    Ok(result_json) => Ok(AsyncProgramSubmitOutcome::Finished(result_json)),
                    Err(error) => Err(anyhow!(error)),
                };
            }
            // The task vanished (panic/abort) inside the window: close the row.
            self.close_run_as_unknown(store.as_deref(), &run_id, started_at.elapsed())
                .await;
            return Err(anyhow!(
                "program.async_handle_lost: run_id={run_id} handle_id={handle_id}"
            ));
        }

        // 2) Promote without holding the pool lock: a slow ledger write must not
        //    serialize unrelated poll/cancel calls. The run now belongs to the
        //    background-handle contract: mark promotion intent immediately so a
        //    terminal wakeup is never lost even if the run finishes before the
        //    handle registration below.
        promoted_marker.store(true, Ordering::SeqCst);
        let promotion = match store.as_ref() {
            Some(store) => {
                store
                    .mark_running(MarkProgramRunRunning {
                        run_id: run_id.clone(),
                        handle_id: handle_id.clone(),
                    })
                    .await
            }
            None => Ok(true),
        };
        if !matches!(promotion, Ok(true)) {
            // A run that finished during the promotion still has a real result.
            if !completion.is_complete() && !completion.is_abandoned() {
                let mut rx = done_rx.clone();
                let _ = tokio::time::timeout(
                    PROMOTION_FAILURE_SETTLE,
                    wait_until_done(&mut rx),
                )
                .await;
            }
            if let Some(result) = completion.peek() {
                return match result {
                    Ok(result_json) => Ok(AsyncProgramSubmitOutcome::Finished(result_json)),
                    Err(error) => Err(anyhow!(error)),
                };
            }
            if completion.is_abandoned() {
                self.close_run_as_unknown(store.as_deref(), &run_id, started_at.elapsed())
                    .await;
                return Err(anyhow!(
                    "program.async_handle_lost: run_id={run_id} handle_id={handle_id}"
                ));
            }
            // The promotion failed but the run is still executing: keep it as an
            // (unpersisted) handle so the write guard and quota have an owner and
            // the caller can still cancel or poll it.
            self.register_handle(
                HandleEntry {
                    handle_id: handle_id.clone(),
                    workspace_id: workspace_id.clone(),
                    session_id: session_id.clone(),
                    program_id: program_id.clone(),
                    run_id: run_id.clone(),
                    started_at,
                    timeout,
                    cancel: token,
                    done_tx,
                    completion,
                    progress,
                    last_zero_poll_at: None,
                    store,
                    join,
                },
                &key,
                reservation,
            );
            return Err(anyhow!(
                "program.async_promotion_failed: run_id={run_id} handle_id={handle_id}"
            ));
        }

        // 3) Register the promoted handle and lazily evict old tombstones.
        self.register_handle(
            HandleEntry {
                handle_id: handle_id.clone(),
                workspace_id,
                session_id,
                program_id,
                run_id: run_id.clone(),
                started_at,
                timeout,
                cancel: token,
                done_tx,
                completion,
                progress,
                last_zero_poll_at: None,
                store,
                join,
            },
            &key,
            reservation,
        );
        Ok(AsyncProgramSubmitOutcome::Running { handle_id, run_id })
    }

    /// Inserts a handle and converts the reservation into it under one lock.
    fn register_handle<R: SlotReservation>(
        &self,
        entry: HandleEntry,
        key: &(String, String),
        reservation: &mut R,
    ) {
        {
            let mut state = self.lock_state();
            release_reservation(&mut state, key);
            state.handles.insert(entry.handle_id.clone(), entry);
            evict_completed_tombstones(&mut state, key);
        }
        reservation.mark_committed();
    }

    /// Waits up to `wait_secs` (clamped to [`MAX_POLL_WAIT_SECS`]) for the
    /// handle to finish. Completed handles remain pollable (idempotent
    /// tombstone); a vanished task closes the ledger and fails with
    /// `program.async_handle_lost`.
    pub(crate) async fn poll_handle(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_id: &str,
        wait_secs: u64,
    ) -> Result<AsyncProgramPollResult> {
        let wait_secs = wait_secs.min(MAX_POLL_WAIT_SECS);
        let mut throttle = None;
        let (completion, mut done_rx, progress, run_id, started_at, task_gone);
        {
            let mut state = self.lock_state();
            let key = (workspace_id.to_owned(), session_id.to_owned());
            evict_completed_tombstones(&mut state, &key);
            let entry = state
                .handles
                .get_mut(handle_id)
                .ok_or_else(|| anyhow!("program.handle_not_found"))?;
            if entry.workspace_id != workspace_id || entry.session_id != session_id {
                return Err(anyhow!("program.handle_not_found"));
            }
            if wait_secs == 0 {
                let minimum = Duration::from_millis(MIN_POLL_ZERO_INTERVAL_MS);
                if let Some(last) = entry.last_zero_poll_at {
                    let elapsed = last.elapsed();
                    if elapsed < minimum {
                        throttle = Some(minimum - elapsed);
                    }
                }
                entry.last_zero_poll_at = Some(Instant::now() + throttle.unwrap_or_default());
            }
            completion = entry.completion.clone();
            done_rx = entry.done_tx.subscribe();
            progress = entry.progress.clone();
            run_id = entry.run_id.clone();
            started_at = entry.started_at;
            task_gone = entry.join.is_finished();
        }
        if let Some(delay) = throttle {
            tokio::time::sleep(delay).await;
        }
        if completion.is_abandoned() || (task_gone && !completion.is_complete()) {
            self.close_lost_handle(workspace_id, session_id, handle_id, started_at)
                .await?;
            return Err(anyhow!(
                "program.async_handle_lost: run_id={run_id} handle_id={handle_id}"
            ));
        }

        let deadline = Instant::now() + Duration::from_secs(wait_secs);
        loop {
            if completion.is_complete() || completion.is_abandoned() {
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, wait_until_done(&mut done_rx)).await {
                Ok(true) => continue,
                Ok(false) | Err(_) => break,
            }
        }

        let snapshot = {
            let state = self.lock_state();
            let Some(entry) = state.handles.get(handle_id) else {
                return Err(anyhow!("program.handle_not_found"));
            };
            if entry.workspace_id != workspace_id || entry.session_id != session_id {
                return Err(anyhow!("program.handle_not_found"));
            }
            let lost = entry.completion.is_abandoned()
                || (entry.join.is_finished() && !entry.completion.is_complete());
            if lost {
                PollSnapshot::Lost
            } else if let Some(result) = entry.completion.peek() {
                PollSnapshot::Terminal(result)
            } else {
                let elapsed = entry.started_at.elapsed();
                // The sandbox enforces the wall clock itself; cancelling here
                // only makes a wedged child observable as interrupted earlier.
                if elapsed > entry.timeout {
                    entry.cancel.cancel();
                }
                let progress_tail = {
                    let buffer = progress
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    buffer
                        .iter()
                        .rev()
                        .take(MAX_PROGRESS_TAIL_LINES)
                        .rev()
                        .cloned()
                        .collect::<Vec<String>>()
                };
                PollSnapshot::Running {
                    elapsed_ms: elapsed.as_millis().min(u64::MAX as u128) as u64,
                    progress_tail,
                }
            }
        };

        match snapshot {
            PollSnapshot::Lost => {
                self.close_lost_handle(workspace_id, session_id, handle_id, started_at)
                    .await?;
                Err(anyhow!(
                    "program.async_handle_lost: run_id={run_id} handle_id={handle_id}"
                ))
            }
            PollSnapshot::Terminal(Ok(result_json)) => {
                Ok(AsyncProgramPollResult::Finished { result_json })
            }
            PollSnapshot::Terminal(Err(error)) => Err(anyhow!(error)),
            PollSnapshot::Running {
                elapsed_ms,
                progress_tail,
            } => Ok(AsyncProgramPollResult::Running {
                handle_id: handle_id.to_owned(),
                run_id,
                elapsed_ms,
                progress_tail,
                throttled: throttle.is_some(),
            }),
        }
    }

    /// Waits up to `wait_secs` for any of the owned handles to reach a terminal
    /// state, returning as soon as one finishes.
    ///
    /// Every handle must be owned by `(workspace_id, session_id)`; any foreign or
    /// unknown handle fails with `program.handle_not_found` so handles cannot be
    /// probed across sessions.
    pub(crate) async fn poll_handles_wait_any(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_ids: &[String],
        wait_secs: u64,
    ) -> Result<AsyncProgramPollBatchSnapshot> {
        if handle_ids.is_empty() {
            return Err(anyhow!("program.input_invalid"));
        }
        let wait_secs = wait_secs.min(MAX_POLL_WAIT_SECS);
        let mut throttle_delay: Option<Duration> = None;
        let mut throttled = HashMap::new();
        let mut done_receivers: Vec<watch::Receiver<bool>> = Vec::with_capacity(handle_ids.len());
        {
            let mut state = self.lock_state();
            let key = (workspace_id.to_owned(), session_id.to_owned());
            evict_completed_tombstones(&mut state, &key);
            for handle_id in handle_ids {
                let entry = state
                    .handles
                    .get(handle_id)
                    .ok_or_else(|| anyhow!("program.handle_not_found"))?;
                if entry.workspace_id != workspace_id || entry.session_id != session_id {
                    return Err(anyhow!("program.handle_not_found"));
                }
            }
            for handle_id in handle_ids {
                let entry = state
                    .handles
                    .get_mut(handle_id)
                    .expect("every handle id was validated above");
                let mut handle_delay = Duration::ZERO;
                if wait_secs == 0 {
                    let minimum = Duration::from_millis(MIN_POLL_ZERO_INTERVAL_MS);
                    if let Some(last) = entry.last_zero_poll_at {
                        let elapsed = last.elapsed();
                        if elapsed < minimum {
                            handle_delay = minimum - elapsed;
                        }
                    }
                    entry.last_zero_poll_at = Some(Instant::now() + handle_delay);
                }
                if handle_delay.is_zero() {
                    throttled.insert(handle_id.clone(), false);
                } else {
                    throttled.insert(handle_id.clone(), true);
                    throttle_delay = Some(
                        throttle_delay.map_or(handle_delay, |current| current.max(handle_delay)),
                    );
                }
                done_receivers.push(entry.done_tx.subscribe());
            }
        }
        if let Some(delay) = throttle_delay {
            tokio::time::sleep(delay).await;
        }

        let (first_snapshot, has_terminal) = self
            .snapshot_poll_batch(workspace_id, session_id, handle_ids, &throttled)
            .await?;
        if has_terminal || wait_secs == 0 {
            return Ok(first_snapshot);
        }

        {
            let mut waiters: Vec<futures::future::BoxFuture<'_, ()>> = done_receivers
                .iter_mut()
                .map(|done_rx| -> futures::future::BoxFuture<'_, ()> {
                    Box::pin(async move {
                        let _ = wait_until_done(done_rx).await;
                    })
                })
                .collect();
            let sleep = tokio::time::sleep(Duration::from_secs(wait_secs));
            waiters.push(Box::pin(async move {
                sleep.await;
            }));
            let _ = futures::future::select_all(waiters).await;
        }

        let (snapshot, _) = self
            .snapshot_poll_batch(workspace_id, session_id, handle_ids, &throttled)
            .await?;
        Ok(snapshot)
    }

    async fn snapshot_poll_batch(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_ids: &[String],
        throttled: &HashMap<String, bool>,
    ) -> Result<(AsyncProgramPollBatchSnapshot, bool)> {
        let rows = {
            let state = self.lock_state();
            let mut rows = Vec::with_capacity(handle_ids.len());
            for handle_id in handle_ids {
                let Some(entry) = state.handles.get(handle_id) else {
                    return Err(anyhow!("program.handle_not_found"));
                };
                if entry.workspace_id != workspace_id || entry.session_id != session_id {
                    return Err(anyhow!("program.handle_not_found"));
                }
                let lost = entry.completion.is_abandoned()
                    || (entry.join.is_finished() && !entry.completion.is_complete());
                if lost {
                    rows.push(BatchPollRow::Lost {
                        handle_id: handle_id.clone(),
                        run_id: entry.run_id.clone(),
                        started_at: entry.started_at,
                    });
                } else if let Some(result) = entry.completion.peek() {
                    rows.push(BatchPollRow::Terminal {
                        handle_id: handle_id.clone(),
                        run_id: entry.run_id.clone(),
                        result,
                    });
                } else {
                    let elapsed = entry.started_at.elapsed();
                    if elapsed > entry.timeout {
                        entry.cancel.cancel();
                    }
                    let progress_tail = {
                        let buffer = entry
                            .progress
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        buffer
                            .iter()
                            .rev()
                            .take(MAX_PROGRESS_TAIL_LINES)
                            .rev()
                            .cloned()
                            .collect::<Vec<String>>()
                    };
                    rows.push(BatchPollRow::Running {
                        handle_id: handle_id.clone(),
                        run_id: entry.run_id.clone(),
                        elapsed_ms: elapsed.as_millis().min(u64::MAX as u128) as u64,
                        progress_tail,
                    });
                }
            }
            rows
        };

        let mut snapshot = AsyncProgramPollBatchSnapshot::default();
        for row in rows {
            match row {
                BatchPollRow::Terminal {
                    handle_id,
                    run_id,
                    result,
                } => match result {
                    Ok(result_json) => snapshot.completed.push(AsyncProgramPollCompletedHandle {
                        handle_id,
                        run_id,
                        result_json: Some(result_json),
                        error: None,
                    }),
                    Err(error) => snapshot.completed.push(AsyncProgramPollCompletedHandle {
                        handle_id,
                        run_id,
                        result_json: None,
                        error: Some(error),
                    }),
                },
                BatchPollRow::Lost {
                    handle_id,
                    run_id,
                    started_at,
                } => {
                    self.close_lost_handle(workspace_id, session_id, &handle_id, started_at)
                        .await?;
                    return Err(anyhow!(
                        "program.async_handle_lost: run_id={run_id} handle_id={handle_id}"
                    ));
                }
                BatchPollRow::Running {
                    handle_id,
                    run_id,
                    elapsed_ms,
                    progress_tail,
                } => {
                    let is_throttled = throttled.get(&handle_id).copied().unwrap_or(false);
                    snapshot.running.push(AsyncProgramPollRunningHandle {
                        handle_id,
                        run_id,
                        elapsed_ms,
                        progress_tail,
                        throttled: is_throttled,
                    });
                }
            }
        }
        let has_terminal = !snapshot.completed.is_empty();
        Ok((snapshot, has_terminal))
    }

    /// Signals a graceful interrupt and reports what the run actually became.
    ///
    /// The entry is never removed here, so a repeated cancel (or a late poll)
    /// still observes the same terminal state. A run that outlives the grace
    /// period keeps its handle and quota and fails with
    /// `program.async_cancel_timeout`.
    pub(crate) async fn cancel_handle(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_id: &str,
    ) -> Result<AsyncProgramCancelOutcome> {
        let (completion, mut done_rx, token, started_at, task_gone, run_id) = {
            let mut state = self.lock_state();
            let key = (workspace_id.to_owned(), session_id.to_owned());
            evict_completed_tombstones(&mut state, &key);
            let Some(entry) = state.handles.get(handle_id) else {
                return Err(anyhow!("program.handle_not_found"));
            };
            if entry.workspace_id != workspace_id || entry.session_id != session_id {
                return Err(anyhow!("program.handle_not_found"));
            }
            (
                entry.completion.clone(),
                entry.done_tx.subscribe(),
                entry.cancel.clone(),
                entry.started_at,
                entry.join.is_finished(),
                entry.run_id.clone(),
            )
        };

        if let Some(result) = completion.peek() {
            return Ok(cancel_outcome_from_terminal(result));
        }
        if completion.is_abandoned() || (task_gone && !completion.is_complete()) {
            self.close_lost_handle(workspace_id, session_id, handle_id, started_at)
                .await?;
            return Ok(AsyncProgramCancelOutcome::AlreadyFinished { result_json: None });
        }

        token.cancel();
        let observed = tokio::time::timeout(CANCEL_GRACE, wait_until_done(&mut done_rx)).await;
        if observed.is_err() && !completion.is_complete() && !completion.is_abandoned() {
            // The child may still be inside its two-phase interrupt: keep the
            // handle (and the quota) so the caller can cancel or poll again.
            return Err(anyhow!(
                "program.async_cancel_timeout: handle_id={handle_id} run_id={run_id}"
            ));
        }
        if let Some(result) = completion.peek() {
            return Ok(cancel_outcome_from_terminal(result));
        }
        // The task ended without a terminal projection (panic/abort).
        self.close_lost_handle(workspace_id, session_id, handle_id, started_at)
            .await?;
        Ok(AsyncProgramCancelOutcome::AlreadyFinished { result_json: None })
    }

    /// Cancels and waits for every live handle owned by one session; completed
    /// tombstones of that session are dropped too. Returns the number of live
    /// handles that were drained.
    pub(crate) async fn drain_session_handles(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> Result<usize> {
        self.drain_matching(|entry| {
            entry.workspace_id == workspace_id && entry.session_id == session_id
        })
        .await
    }

    /// Cancels and waits for every live handle in the process. Process shutdown
    /// is still covered by the startup reconciliation of leftover rows, so this
    /// is only an additional best-effort drain.
    #[allow(dead_code)]
    pub(crate) async fn shutdown_all(&self) -> Result<()> {
        self.drain_matching(|_| true).await?;
        Ok(())
    }

    async fn drain_matching<F>(&self, matches: F) -> Result<usize>
    where
        F: Fn(&HandleEntry) -> bool,
    {
        let live: Vec<HandleEntry> = {
            let mut state = self.lock_state();
            let selected: Vec<String> = state
                .handles
                .iter()
                .filter(|(_, entry)| matches(entry))
                .map(|(handle_id, _)| handle_id.clone())
                .collect();
            let mut live = Vec::new();
            for handle_id in selected {
                if let Some(entry) = state.handles.remove(&handle_id) {
                    if !entry.completion.is_complete() {
                        live.push(entry);
                    }
                }
            }
            live
        };
        if live.is_empty() {
            return Ok(0);
        }
        let count = live.len();
        let deadline = Instant::now() + CANCEL_GRACE;
        let mut receivers = Vec::with_capacity(count);
        for entry in &live {
            entry.cancel.cancel();
            receivers.push(entry.done_tx.subscribe());
        }
        for mut done_rx in receivers {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let _ = tokio::time::timeout(remaining, wait_until_done(&mut done_rx)).await;
        }
        Ok(count)
    }

    /// Closes a run whose background task vanished, as `outcome_unknown`.
    async fn close_run_as_unknown(
        &self,
        store: Option<&dyn ProgramRunStorePort>,
        run_id: &str,
        elapsed: Duration,
    ) {
        let Some(store) = store else {
            return;
        };
        let finished_at = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned());
        if let Err(error) = store
            .mark_finished(MarkProgramRunFinished {
                run_id: run_id.to_owned(),
                outcome: ProgramOutcome::OutcomeUnknown,
                exit_code: None,
                elapsed_ms: elapsed.as_millis().min(u64::MAX as u128) as u64,
                link_json: None,
                artifact_refs_json: None,
                finished_at,
            })
            .await
        {
            tracing::error!(
                run_id,
                error = %error,
                "failed to close a lost managed program run as outcome_unknown"
            );
        }
    }

    /// Removes a lost handle and closes its ledger row.
    async fn close_lost_handle(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_id: &str,
        started_at: Instant,
    ) -> Result<()> {
        let removed = {
            let mut state = self.lock_state();
            let owned = state.handles.get(handle_id).is_some_and(|entry| {
                entry.workspace_id == workspace_id && entry.session_id == session_id
            });
            if !owned {
                return Err(anyhow!("program.handle_not_found"));
            }
            state.handles.remove(handle_id)
        };
        let Some(entry) = removed else {
            return Err(anyhow!("program.handle_not_found"));
        };
        self.close_run_as_unknown(entry.store.as_deref(), &entry.run_id, started_at.elapsed())
            .await;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn active_handle_count(&self, workspace_id: &str, session_id: &str) -> usize {
        let state = self.lock_state();
        let key = (workspace_id.to_owned(), session_id.to_owned());
        live_handles(&state, &key)
    }

    #[cfg(test)]
    pub(crate) fn completed_handle_count(&self, workspace_id: &str, session_id: &str) -> usize {
        self.lock_state()
            .handles
            .values()
            .filter(|entry| {
                entry.workspace_id == workspace_id
                    && entry.session_id == session_id
                    && entry.completion.is_complete()
            })
            .count()
    }
}

fn live_handles(state: &ManagerState, key: &(String, String)) -> usize {
    state
        .handles
        .values()
        .filter(|entry| {
            entry.workspace_id == key.0
                && entry.session_id == key.1
                && !entry.completion.is_complete()
                && !entry.completion.is_abandoned()
        })
        .count()
}

fn reserved_slots(state: &ManagerState, key: &(String, String)) -> usize {
    state.reservations.get(key).copied().unwrap_or(0)
}

fn release_reservation(state: &mut ManagerState, key: &(String, String)) {
    if let Some(count) = state.reservations.get_mut(key) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            state.reservations.remove(key);
        }
    }
}

/// Evicts the oldest completed tombstones of one session beyond
/// [`MAX_COMPLETED_HANDLES_PER_SESSION`]. Called on every insertion and on any
/// poll/cancel interaction, so the pool cannot grow without bound.
fn evict_completed_tombstones(state: &mut ManagerState, key: &(String, String)) {
    let mut completed: Vec<(String, Instant)> = state
        .handles
        .iter()
        .filter(|(_, entry)| entry.workspace_id == key.0 && entry.session_id == key.1)
        .filter_map(|(handle_id, entry)| {
            entry
                .completion
                .completed_at()
                .map(|completed_at| (handle_id.clone(), completed_at))
        })
        .collect();
    if completed.len() <= MAX_COMPLETED_HANDLES_PER_SESSION {
        return;
    }
    completed.sort_by_key(|(_, completed_at)| *completed_at);
    let excess = completed.len() - MAX_COMPLETED_HANDLES_PER_SESSION;
    for (handle_id, _) in completed.into_iter().take(excess) {
        state.handles.remove(&handle_id);
    }
}

/// Maps a terminal projection to the cancel contract: only the run's own
/// `interrupted` outcome may be reported as `Interrupted`.
fn cancel_outcome_from_terminal(result: Result<String, String>) -> AsyncProgramCancelOutcome {
    match result {
        Ok(result_json) => {
            let interrupted = serde_json::from_str::<serde_json::Value>(&result_json)
                .ok()
                .and_then(|value| value.get("outcome").and_then(|outcome| outcome.as_str()).map(str::to_owned))
                .is_some_and(|outcome| outcome == "interrupted");
            if interrupted {
                AsyncProgramCancelOutcome::Interrupted
            } else {
                AsyncProgramCancelOutcome::AlreadyFinished {
                    result_json: Some(result_json),
                }
            }
        }
        Err(_) => AsyncProgramCancelOutcome::AlreadyFinished { result_json: None },
    }
}

/// Resolves once the completion flag flips. Returns `false` when the background
/// task disappeared without publishing a completion.
async fn wait_until_done(done_rx: &mut watch::Receiver<bool>) -> bool {
    loop {
        if *done_rx.borrow_and_update() {
            return true;
        }
        if done_rx.changed().await.is_err() {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc, Mutex,
        },
        time::{Duration, Instant},
    };

    use anyhow::Result;
    use async_trait::async_trait;
    use zen_agent_domain::{ProgramRunRecord, ProgramRunState, ProgramSubcommandClass, SecurityDigest};
    use zen_agent_ports::{
        MarkProgramRunFinished, MarkProgramRunRunning, ProgramRunListFilter, ProgramRunStorePort,
    };

    use crate::app::program_run_recovery::ProgramWriteLockTable;

    use super::*;

    const INTERRUPTED_JSON: &str =
        r#"{"contract_kind":"fixed_program_result/v1","outcome":"interrupted","reason_code":"program.interrupted"}"#;
    const SUCCEEDED_JSON: &str =
        r#"{"contract_kind":"fixed_program_result/v1","outcome":"succeeded","run_id":"run_fixture"}"#;

    fn digest() -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{}", "0".repeat(64))).expect("digest")
    }

    fn run_record(run_id: &str) -> ProgramRunRecord {
        ProgramRunRecord {
            run_id: run_id.to_owned(),
            workspace_id: "ws-async".to_owned(),
            session_id: "session-async".to_owned(),
            task_id: "task-async".to_owned(),
            program_id: "anim".to_owned(),
            registry_digest: digest(),
            subcommand: "shot generate".to_owned(),
            classification: ProgramSubcommandClass::Write,
            argv_json: "[\"shot\",\"generate\"]".to_owned(),
            argv_digest: digest(),
            intent_id: "intent_async".to_owned(),
            recovery_of: None,
            state: ProgramRunState::Started,
            outcome: None,
            exit_code: None,
            elapsed_ms: None,
            link_json: None,
            handle_id: None,
            artifact_refs_json: None,
            started_at: "2026-12-14T00:00:00Z".to_owned(),
            finished_at: None,
        }
    }

    /// Ledger double that records lifecycle calls. The manager itself (handle
    /// pool, promotion ordering, quota, tombstone lifetime, throttle) is
    /// exercised for real; this only replaces the SQLite row.
    #[derive(Default)]
    struct RecordingStore {
        inner: Mutex<RecordingStoreState>,
    }

    #[derive(Default)]
    struct RecordingStoreState {
        runs: HashMap<String, ProgramRunRecord>,
        mark_running_calls: usize,
        mark_finished_calls: usize,
        fail_promotion: bool,
    }

    impl RecordingStore {
        fn mark_running_calls(&self) -> usize {
            self.inner.lock().expect("store lock").mark_running_calls
        }

        fn mark_finished_calls(&self) -> usize {
            self.inner.lock().expect("store lock").mark_finished_calls
        }

        fn state_of(&self, run_id: &str) -> Option<ProgramRunState> {
            self.inner
                .lock()
                .expect("store lock")
                .runs
                .get(run_id)
                .map(|run| run.state)
        }

        fn outcome_of(&self, run_id: &str) -> Option<ProgramOutcome> {
            self.inner
                .lock()
                .expect("store lock")
                .runs
                .get(run_id)
                .and_then(|run| run.outcome)
        }

        fn handle_of(&self, run_id: &str) -> Option<String> {
            self.inner
                .lock()
                .expect("store lock")
                .runs
                .get(run_id)
                .and_then(|run| run.handle_id.clone())
        }

        fn seed(&self, record: ProgramRunRecord) {
            self.inner
                .lock()
                .expect("store lock")
                .runs
                .insert(record.run_id.clone(), record);
        }
    }

    #[async_trait]
    impl ProgramRunStorePort for RecordingStore {
        async fn insert_started(&self, record: ProgramRunRecord) -> Result<()> {
            self.inner
                .lock()
                .expect("store lock")
                .runs
                .insert(record.run_id.clone(), record);
            Ok(())
        }

        async fn mark_finished(&self, update: MarkProgramRunFinished) -> Result<bool> {
            let mut state = self.inner.lock().expect("store lock");
            state.mark_finished_calls += 1;
            let Some(run) = state.runs.get_mut(&update.run_id) else {
                return Ok(false);
            };
            run.state = ProgramRunState::Finished;
            run.outcome = Some(update.outcome);
            run.exit_code = update.exit_code;
            run.elapsed_ms = Some(update.elapsed_ms);
            run.link_json = update.link_json;
            run.artifact_refs_json = update.artifact_refs_json;
            run.finished_at = Some(update.finished_at);
            Ok(true)
        }

        async fn mark_running(&self, update: MarkProgramRunRunning) -> Result<bool> {
            let mut state = self.inner.lock().expect("store lock");
            state.mark_running_calls += 1;
            if state.fail_promotion {
                return Ok(false);
            }
            let Some(run) = state.runs.get_mut(&update.run_id) else {
                return Ok(false);
            };
            if run.state != ProgramRunState::Started {
                return Ok(false);
            }
            run.state = ProgramRunState::Running;
            run.handle_id = Some(update.handle_id);
            Ok(true)
        }

        async fn reconcile_startup_started(
            &self,
            _finished_at: &str,
        ) -> Result<Vec<ProgramRunRecord>> {
            Ok(Vec::new())
        }

        async fn find_unresolved_unknown_run(
            &self,
            _workspace_id: &str,
            _session_id: &str,
            _program_id: &str,
        ) -> Result<Option<ProgramRunRecord>> {
            Ok(None)
        }

        async fn has_succeeded_write_for_argv(
            &self,
            _workspace_id: &str,
            _session_id: &str,
            _program_id: &str,
            _argv_digest: &str,
        ) -> Result<bool> {
            Ok(false)
        }

        async fn update_prior_link_recovery(
            &self,
            _prior_run_id: &str,
            _updated_link_json: &str,
        ) -> Result<bool> {
            Ok(false)
        }

        async fn list_runs(&self, _filter: ProgramRunListFilter) -> Result<Vec<ProgramRunRecord>> {
            Ok(self
                .inner
                .lock()
                .expect("store lock")
                .runs
                .values()
                .cloned()
                .collect())
        }
    }

    fn spec_with(
        run_id: &str,
        store: Option<Arc<dyn ProgramRunStorePort>>,
    ) -> ProgramAsyncRunSpec {
        ProgramAsyncRunSpec {
            workspace_id: "ws-async".to_owned(),
            session_id: "session-async".to_owned(),
            program_id: "anim".to_owned(),
            run_id: run_id.to_owned(),
            handle_id: format!("handle_{run_id}"),
            started_at: Instant::now(),
            timeout: Duration::from_secs(30),
            store,
            write_lock: None,
            observer: None,
            progress: Arc::new(Mutex::new(VecDeque::new())),
            promoted_marker: Arc::new(AtomicBool::new(false)),
        }
    }

    fn spec(run_id: &str) -> ProgramAsyncRunSpec {
        spec_with(run_id, None)
    }

    fn running_handle(outcome: &AsyncProgramSubmitOutcome) -> (&str, &str) {
        match outcome {
            AsyncProgramSubmitOutcome::Running { handle_id, run_id } => (handle_id, run_id),
            AsyncProgramSubmitOutcome::Finished(_) => {
                panic!("expected the run to be promoted to a background handle")
            }
        }
    }

    #[tokio::test]
    async fn fast_completion_within_wait_secs_returns_finished_without_handle() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let store = Arc::new(RecordingStore::default());
        store.seed(run_record("run_fast"));
        let spec = spec_with(
            "run_fast",
            Some(store.clone() as Arc<dyn ProgramRunStorePort>),
        );

        let started = Instant::now();
        let outcome = manager
            .submit_or_promote(spec, 2, |_token| {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    Ok(SUCCEEDED_JSON.to_owned())
                })
            })
            .await?;

        match outcome {
            AsyncProgramSubmitOutcome::Finished(result_json) => {
                assert_eq!(result_json, SUCCEEDED_JSON);
            }
            AsyncProgramSubmitOutcome::Running { handle_id, .. } => {
                panic!("a run finishing inside the wait window must not register handle {handle_id}")
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "a fast completion must not block for the whole wait window"
        );
        assert_eq!(
            manager.active_handle_count("ws-async", "session-async"),
            0,
            "a fast completion must not leave a registered handle"
        );
        assert_eq!(
            store.mark_running_calls(),
            0,
            "a run that finishes inside the wait window must never be promoted to RUNNING"
        );
        assert_eq!(
            store.state_of("run_fast"),
            Some(ProgramRunState::Started),
            "the manager must not promote or close the ledger row on the fast path"
        );
        assert_eq!(
            store.mark_finished_calls(),
            0,
            "the manager itself never closes the ledger row"
        );
        Ok(())
    }

    #[tokio::test]
    async fn slow_run_promotes_to_running_keeps_write_lock_and_completes_on_poll() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let store = Arc::new(RecordingStore::default());
        store.seed(run_record("run_slow"));
        let table = ProgramWriteLockTable::default();
        let guard = table.try_acquire("ws-async", "session-async", "anim")?;
        let mut spec = spec_with(
            "run_slow",
            Some(store.clone() as Arc<dyn ProgramRunStorePort>),
        );
        spec.write_lock = Some(guard);

        let started = Instant::now();
        // One-second window against a three-second run: the handle may only be
        // registered after the window is exhausted.
        let outcome = manager
            .submit_or_promote(spec, 1, |_token| {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    Ok(SUCCEEDED_JSON.to_owned())
                })
            })
            .await?;
        let (handle_id, run_id) = running_handle(&outcome);
        let handle_id = handle_id.to_owned();
        let run_id = run_id.to_owned();
        assert_eq!(run_id, "run_slow");
        assert!(
            started.elapsed() >= Duration::from_millis(900),
            "the submit must wait out the window before promoting, got {:?}",
            started.elapsed()
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "the submit must return before the run finishes"
        );
        assert_eq!(
            manager.active_handle_count("ws-async", "session-async"),
            1,
            "the promoted run must be registered as a live handle"
        );
        assert_eq!(
            store.state_of("run_slow"),
            Some(ProgramRunState::Running),
            "promotion must persist RUNNING"
        );
        assert_eq!(
            store.handle_of("run_slow").as_deref(),
            Some(handle_id.as_str())
        );

        // The background future keeps owning the write scope: an overlapping
        // write must still be rejected while the handle is live.
        assert!(
            table.is_write_in_flight("ws-async", "session-async", "anim"),
            "the write lock must stay held by the background handle"
        );
        let blocked = table
            .try_acquire("ws-async", "session-async", "anim")
            .err()
            .expect("an overlapping write must be rejected");
        assert!(
            blocked.to_string().contains("program.write_in_flight"),
            "overlapping write reason: {blocked}"
        );

        let polled = manager
            .poll_handle("ws-async", "session-async", &handle_id, 10)
            .await?;
        match polled {
            AsyncProgramPollResult::Finished { result_json } => {
                assert_eq!(result_json, SUCCEEDED_JSON);
            }
            AsyncProgramPollResult::Running { elapsed_ms, .. } => {
                panic!("poll must observe the completed run, elapsed_ms={elapsed_ms}")
            }
        }
        assert!(
            !table.is_write_in_flight("ws-async", "session-async", "anim"),
            "the write lock must be released once the background run finished"
        );
        assert_eq!(manager.active_handle_count("ws-async", "session-async"), 0);
        // A completed handle is a tombstone: polling again is idempotent.
        assert_eq!(manager.completed_handle_count("ws-async", "session-async"), 1);
        match manager
            .poll_handle("ws-async", "session-async", &handle_id, 0)
            .await?
        {
            AsyncProgramPollResult::Finished { result_json } => {
                assert_eq!(result_json, SUCCEEDED_JSON);
            }
            AsyncProgramPollResult::Running { .. } => panic!("tombstone poll must stay terminal"),
        }
        assert_eq!(
            store.mark_finished_calls(),
            0,
            "the manager itself never closes the ledger row"
        );
        Ok(())
    }

    #[tokio::test]
    async fn rejects_fifth_concurrent_handle_without_spawning_it() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        for index in 0..MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION {
            let outcome = manager
                .submit_or_promote(spec(&format!("run_limit_{index}")), 0, |token| {
                    Box::pin(async move {
                        token.cancelled().await;
                        Ok(INTERRUPTED_JSON.to_owned())
                    })
                })
                .await?;
            running_handle(&outcome);
        }
        assert_eq!(
            manager.active_handle_count("ws-async", "session-async"),
            MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION
        );

        let spawned = Arc::new(AtomicUsize::new(0));
        let spawned_in_closure = spawned.clone();
        let error = manager
            .submit_or_promote(spec("run_limit_5"), 0, move |token| {
                spawned_in_closure.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await
            .err()
            .expect("a fifth concurrent handle must be rejected");
        assert!(
            error.to_string().contains("program.async_limit_exceeded"),
            "fifth-handle rejection reason: {error}"
        );
        assert_eq!(
            spawned.load(Ordering::SeqCst),
            0,
            "a rejected fifth submission must never start its background run"
        );

        assert_eq!(
            manager
                .drain_session_handles("ws-async", "session-async")
                .await?,
            MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION
        );
        assert_eq!(manager.active_handle_count("ws-async", "session-async"), 0);
        Ok(())
    }

    #[tokio::test]
    async fn zero_wait_poll_enforces_minimum_throttle_window() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let spec = spec("run_throttle");
        let progress = spec.progress.clone();
        let outcome = manager
            .submit_or_promote(spec, 0, |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        let handle_id = running_handle(&outcome).0.to_owned();

        for index in 0..25 {
            progress
                .lock()
                .expect("progress lock")
                .push_back(format!("progress-line-{index}"));
        }

        let first = manager
            .poll_handle("ws-async", "session-async", &handle_id, 0)
            .await?;
        match first {
            AsyncProgramPollResult::Running {
                progress_tail,
                throttled,
                ..
            } => {
                assert!(!throttled, "the first zero-wait poll is not throttled");
                assert_eq!(
                    progress_tail.len(),
                    MAX_PROGRESS_TAIL_LINES,
                    "the progress tail is capped at {MAX_PROGRESS_TAIL_LINES} lines"
                );
                assert_eq!(
                    progress_tail.first().map(String::as_str),
                    Some("progress-line-5"),
                    "the tail must keep the newest lines"
                );
                assert_eq!(
                    progress_tail.last().map(String::as_str),
                    Some("progress-line-24")
                );
            }
            AsyncProgramPollResult::Finished { result_json } => {
                panic!("the throttled run must still be running: {result_json}")
            }
        }

        let second_started = Instant::now();
        let second = manager
            .poll_handle("ws-async", "session-async", &handle_id, 0)
            .await?;
        let elapsed = second_started.elapsed();
        match second {
            AsyncProgramPollResult::Running { throttled, .. } => {
                assert!(
                    throttled,
                    "a back-to-back zero-wait poll must report throttled=true"
                );
                assert!(
                    elapsed >= Duration::from_millis(900),
                    "a back-to-back zero-wait poll must wait out the {MIN_POLL_ZERO_INTERVAL_MS}ms window, got {elapsed:?}"
                );
            }
            AsyncProgramPollResult::Finished { .. } => panic!("run must still be live"),
        }

        assert_eq!(
            manager
                .drain_session_handles("ws-async", "session-async")
                .await?,
            1
        );
        Ok(())
    }

    #[tokio::test]
    async fn cancel_reports_the_terminal_state_and_keeps_the_tombstone() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let cancelled = Arc::new(AtomicBool::new(false));
        let observed = cancelled.clone();
        let outcome = manager
            .submit_or_promote(spec("run_cancel"), 0, move |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    observed.store(true, Ordering::SeqCst);
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        let handle_id = running_handle(&outcome).0.to_owned();

        let cancel_outcome = manager
            .cancel_handle("ws-async", "session-async", &handle_id)
            .await?;
        assert_eq!(cancel_outcome, AsyncProgramCancelOutcome::Interrupted);
        assert!(
            cancelled.load(Ordering::SeqCst),
            "the background future must observe the handle cancellation token"
        );
        assert_eq!(manager.active_handle_count("ws-async", "session-async"), 0);
        // Repeating the cancel reports the same terminal truth.
        assert_eq!(
            manager
                .cancel_handle("ws-async", "session-async", &handle_id)
                .await?,
            AsyncProgramCancelOutcome::Interrupted,
            "a cancelled run keeps its interrupted terminal state"
        );
        // An unknown handle is a not-found, not an existence probe.
        assert!(
            manager
                .cancel_handle("ws-async", "session-async", "handle_missing")
                .await
                .is_err()
        );

        for index in 0..2 {
            let outcome = manager
                .submit_or_promote(spec(&format!("run_drain_{index}")), 0, |token| {
                    Box::pin(async move {
                        token.cancelled().await;
                        Ok(INTERRUPTED_JSON.to_owned())
                    })
                })
                .await?;
            running_handle(&outcome);
        }
        assert_eq!(
            manager
                .drain_session_handles("ws-async", "session-async")
                .await?,
            2,
            "tombstones do not count as live handles"
        );
        assert_eq!(manager.active_handle_count("ws-async", "session-async"), 0);
        Ok(())
    }

    #[tokio::test]
    async fn handles_are_scoped_to_their_workspace_and_session() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let outcome = manager
            .submit_or_promote(spec("run_scoped"), 0, |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        let handle_id = running_handle(&outcome).0.to_owned();

        for (workspace_id, session_id) in [
            ("ws-someone-else", "session-async"),
            ("ws-async", "session-someone-else"),
        ] {
            let error = manager
                .poll_handle(workspace_id, session_id, &handle_id, 0)
                .await
                .err()
                .expect("cross-session poll must fail closed");
            assert!(
                error.to_string().contains("program.handle_not_found"),
                "cross-session poll reason: {error}"
            );
            let cancel_error = manager
                .cancel_handle(workspace_id, session_id, &handle_id)
                .await
                .err()
                .expect("cross-session cancel must fail closed");
            assert!(
                cancel_error.to_string().contains("program.handle_not_found"),
                "cross-session cancel reason: {cancel_error}"
            );
        }
        assert_eq!(
            manager
                .cancel_handle("ws-async", "session-async", &handle_id)
                .await?,
            AsyncProgramCancelOutcome::Interrupted
        );
        Ok(())
    }

    #[tokio::test]
    async fn lost_handle_poll_fails_closed_and_frees_the_quota() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let store = Arc::new(RecordingStore::default());
        store.seed(run_record("run_lost"));
        let lost_spec = spec_with(
            "run_lost",
            Some(store.clone() as Arc<dyn ProgramRunStorePort>),
        );
        let outcome = manager
            .submit_or_promote(lost_spec, 0, |_token| {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    panic!("simulated background handle loss");
                })
            })
            .await?;
        let handle_id = running_handle(&outcome).0.to_owned();
        assert_eq!(manager.active_handle_count("ws-async", "session-async"), 1);

        // Poll must not hang on a vanished task, and the quota must be released.
        let error = manager
            .poll_handle("ws-async", "session-async", &handle_id, 5)
            .await
            .expect_err("a lost handle must not report Running forever");
        assert!(
            error.to_string().contains("program.async_handle_lost"),
            "lost-handle poll reason: {error}"
        );
        assert_eq!(
            store.state_of("run_lost"),
            Some(ProgramRunState::Finished),
            "a lost run must have its ledger row closed"
        );
        assert_eq!(
            store.outcome_of("run_lost"),
            Some(ProgramOutcome::OutcomeUnknown),
            "a lost run must be reconciled as outcome_unknown"
        );
        assert_eq!(manager.active_handle_count("ws-async", "session-async"), 0);
        assert_eq!(manager.completed_handle_count("ws-async", "session-async"), 0);
        assert!(
            manager
                .poll_handle("ws-async", "session-async", &handle_id, 0)
                .await
                .is_err(),
            "a closed lost handle must be gone"
        );

        // The freed slot is immediately reusable.
        let again = manager
            .submit_or_promote(spec("run_after_loss"), 0, |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        running_handle(&again);
        manager
            .drain_session_handles("ws-async", "session-async")
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn completed_unpolled_handles_do_not_hold_quota_and_stay_pollable() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        for index in 0..MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION {
            let outcome = manager
                .submit_or_promote(spec(&format!("run_done_{index}")), 0, move |_token| {
                    Box::pin(async move {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        Ok(format!("{{\"outcome\":\"succeeded\",\"index\":{index}}}"))
                    })
                })
                .await?;
            running_handle(&outcome);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            manager.active_handle_count("ws-async", "session-async"),
            0,
            "completed-but-unpolled handles must not hold the quota"
        );
        assert_eq!(
            manager.completed_handle_count("ws-async", "session-async"),
            MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION
        );

        // A full session slot is available again without polling the tombstones.
        let outcome = manager
            .submit_or_promote(spec("run_new_slot"), 0, |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        running_handle(&outcome);

        // The tombstone still serves the terminal result idempotently.
        for index in 0..MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION {
            let handle_id = format!("handle_run_done_{index}");
            for _ in 0..2 {
                match manager
                    .poll_handle("ws-async", "session-async", &handle_id, 0)
                    .await?
                {
                    AsyncProgramPollResult::Finished { result_json } => {
                        assert!(
                            result_json.contains(&format!("\"index\":{index}")),
                            "tombstone {handle_id} must keep its own result: {result_json}"
                        );
                    }
                    AsyncProgramPollResult::Running { .. } => {
                        panic!("a completed handle must never report Running")
                    }
                }
            }
        }
        manager
            .drain_session_handles("ws-async", "session-async")
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn tombstones_are_bounded_per_session() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let total = MAX_COMPLETED_HANDLES_PER_SESSION + 2;
        for index in 0..total {
            let outcome = manager
                .submit_or_promote(spec(&format!("run_tomb_{index}")), 0, move |_token| {
                    Box::pin(async move {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                        Ok(format!("{{\"outcome\":\"succeeded\",\"index\":{index}}}"))
                    })
                })
                .await?;
            running_handle(&outcome);
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        // Trigger a lazy eviction pass.
        let outcome = manager
            .submit_or_promote(spec("run_tomb_trigger"), 0, |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        running_handle(&outcome);
        assert!(
            manager.completed_handle_count("ws-async", "session-async")
                <= MAX_COMPLETED_HANDLES_PER_SESSION,
            "completed tombstones must stay bounded"
        );
        // The oldest tombstone was evicted, the newest still answers.
        let oldest = manager
            .poll_handle("ws-async", "session-async", "handle_run_tomb_0", 0)
            .await;
        assert!(
            oldest.is_err(),
            "the oldest tombstone must be evicted, got {oldest:?}"
        );
        let newest = format!("handle_run_tomb_{}", total - 1);
        match manager
            .poll_handle("ws-async", "session-async", &newest, 0)
            .await?
        {
            AsyncProgramPollResult::Finished { result_json } => {
                assert!(result_json.contains("\"outcome\":\"succeeded\""));
            }
            AsyncProgramPollResult::Running { .. } => panic!("tombstone must be terminal"),
        }
        manager
            .drain_session_handles("ws-async", "session-async")
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn cancel_racing_a_successful_completion_reports_already_finished() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        // The future ignores the interrupt and completes successfully: the cancel
        // must report the real outcome, never a false `interrupted`.
        let outcome = manager
            .submit_or_promote(spec("run_race"), 0, |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(SUCCEEDED_JSON.to_owned())
                })
            })
            .await?;
        let handle_id = running_handle(&outcome).0.to_owned();

        let cancel_outcome = manager
            .cancel_handle("ws-async", "session-async", &handle_id)
            .await?;
        match cancel_outcome {
            AsyncProgramCancelOutcome::AlreadyFinished { result_json } => {
                assert_eq!(
                    result_json.as_deref(),
                    Some(SUCCEEDED_JSON),
                    "cancel must hand back the real terminal projection"
                );
            }
            AsyncProgramCancelOutcome::Interrupted => {
                panic!("a successful completion must not be reported as interrupted")
            }
        }
        manager
            .drain_session_handles("ws-async", "session-async")
            .await?;
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn cancel_grace_timeout_keeps_the_handle_and_quota() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let outcome = manager
            .submit_or_promote(spec("run_stuck"), 0, |_token| {
                Box::pin(async move {
                    // Ignores the interrupt entirely.
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        let handle_id = running_handle(&outcome).0.to_owned();

        let error = manager
            .cancel_handle("ws-async", "session-async", &handle_id)
            .await
            .expect_err("a run outliving the grace period must not report interrupted");
        assert!(
            error.to_string().contains("program.async_cancel_timeout"),
            "cancel-timeout reason: {error}"
        );
        assert_eq!(
            manager.active_handle_count("ws-async", "session-async"),
            1,
            "a timed-out cancel must keep the handle and its quota"
        );
        // The handle is still observable and can be drained.
        let polled = manager
            .poll_handle("ws-async", "session-async", &handle_id, 0)
            .await?;
        assert!(matches!(
            polled,
            AsyncProgramPollResult::Running { .. }
        ));
        manager
            .drain_session_handles("ws-async", "session-async")
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn failed_promotion_keeps_the_write_lock_owned_by_a_pollable_handle() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let store = Arc::new(RecordingStore::default());
        {
            store.inner.lock().expect("store lock").fail_promotion = true;
        }
        let table = ProgramWriteLockTable::default();
        let guard = table.try_acquire("ws-async", "session-async", "anim")?;
        let mut spec = spec_with(
            "run_promo_fail",
            Some(store.clone() as Arc<dyn ProgramRunStorePort>),
        );
        spec.write_lock = Some(guard);

        let error = manager
            .submit_or_promote(spec, 0, |token| {
                Box::pin(async move {
                    // Long enough to outlive the promotion-failure settle window.
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await
            .expect_err("a failed RUNNING promotion must fail closed");
        let message = error.to_string();
        assert!(
            message.contains("program.async_promotion_failed"),
            "promotion failure reason: {message}"
        );
        assert!(
            table.is_write_in_flight("ws-async", "session-async", "anim"),
            "the failed promotion must leave the write guard owned by the retained handle"
        );
        let handle_id = message
            .split("handle_id=")
            .nth(1)
            .map(|tail| tail.split_whitespace().next().unwrap_or_default().to_owned())
            .expect("the promotion failure must name the retained handle");
        assert_eq!(manager.active_handle_count("ws-async", "session-async"), 1);

        assert_eq!(
            manager
                .cancel_handle("ws-async", "session-async", &handle_id)
                .await?,
            AsyncProgramCancelOutcome::Interrupted
        );
        assert!(
            !table.is_write_in_flight("ws-async", "session-async", "anim"),
            "cancelling the retained handle must release the write guard"
        );
        assert_eq!(manager.active_handle_count("ws-async", "session-async"), 0);
        Ok(())
    }

    #[tokio::test]
    async fn poll_handles_wait_any_returns_immediately_when_faster_handle_finishes() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let fast_outcome = manager
            .submit_or_promote(spec("run_wait_fast"), 0, |_token| {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    Ok(SUCCEEDED_JSON.to_owned())
                })
            })
            .await?;
        let fast_handle = running_handle(&fast_outcome).0.to_owned();

        let slow_spec = spec("run_wait_slow");
        let slow_progress = slow_spec.progress.clone();
        let slow_outcome = manager
            .submit_or_promote(slow_spec, 0, |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        let (slow_handle, slow_run) = running_handle(&slow_outcome);
        let slow_handle = slow_handle.to_owned();
        let slow_run = slow_run.to_owned();
        slow_progress
            .lock()
            .expect("progress lock")
            .push_back("slow progress line".to_owned());

        let started = Instant::now();
        let snapshot = manager
            .poll_handles_wait_any(
                "ws-async",
                "session-async",
                &[fast_handle.clone(), slow_handle.clone()],
                10,
            )
            .await?;
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(1500),
            "wait_any must return as soon as the faster handle finishes, waited {elapsed:?}"
        );
        assert_eq!(snapshot.completed.len(), 1, "one handle must be terminal");
        assert_eq!(snapshot.completed[0].handle_id, fast_handle);
        assert!(
            snapshot.completed[0]
                .result_json
                .as_deref()
                .is_some_and(|json| json.contains("\"outcome\":\"succeeded\"")),
            "the completed handle must expose its terminal projection: {:?}",
            snapshot.completed[0].result_json
        );
        assert_eq!(snapshot.running.len(), 1, "the slower handle must be running");
        assert_eq!(snapshot.running[0].handle_id, slow_handle);
        assert_eq!(snapshot.running[0].run_id, slow_run);
        assert_eq!(
            snapshot.running[0].progress_tail,
            vec!["slow progress line".to_owned()]
        );

        manager
            .drain_session_handles("ws-async", "session-async")
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn poll_elapsed_uses_the_real_run_start() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let mut spec = spec("run_elapsed");
        spec.started_at = Instant::now() - Duration::from_secs(5);
        let outcome = manager
            .submit_or_promote(spec, 0, |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        let handle_id = running_handle(&outcome).0.to_owned();
        match manager
            .poll_handle("ws-async", "session-async", &handle_id, 0)
            .await?
        {
            AsyncProgramPollResult::Running { elapsed_ms, .. } => {
                assert!(
                    elapsed_ms >= 5_000,
                    "elapsed must be measured from the real run start, got {elapsed_ms}ms"
                );
            }
            AsyncProgramPollResult::Finished { .. } => panic!("run must still be live"),
        }
        manager
            .drain_session_handles("ws-async", "session-async")
            .await?;
        Ok(())
    }

    #[test]
    fn auto_resume_gate_enforces_stop_busy_budget_and_run_id_idempotency() {
        let manager = ProgramAsyncRunManager::new();
        let base = || AutoResumeGateInput {
            wakeup_mode: ProgramAsyncWakeupMode::AutoResume,
            workspace_id: "ws".to_owned(),
            session_id: "s1".to_owned(),
            run_id: "run_1".to_owned(),
            max_auto_resume_per_session: 2,
            session_eligible: true,
            outcome: ProgramOutcome::Succeeded,
            has_stop_directive: false,
            session_busy_or_pending_approval: false,
        };

        assert_eq!(
            manager.evaluate_auto_resume_gate(base()),
            AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::SessionIneligible
            },
            "auto_resume fails closed when no resume hook is installed"
        );

        manager.set_auto_resume_hook(Arc::new(ClosureProgramAutoResumeHook::new(Arc::new(
            |_request: ProgramAutoResumeRequest| Ok(()),
        ))));

        let mut notify_only = base();
        notify_only.wakeup_mode = ProgramAsyncWakeupMode::NotifyOnly;
        assert_eq!(
            manager.evaluate_auto_resume_gate(notify_only),
            AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::NotifyOnly
            }
        );

        let mut ineligible = base();
        ineligible.session_eligible = false;
        assert_eq!(
            manager.evaluate_auto_resume_gate(ineligible),
            AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::SessionIneligible
            }
        );

        let mut stop = base();
        stop.has_stop_directive = true;
        assert_eq!(
            manager.evaluate_auto_resume_gate(stop),
            AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::StopDirectiveActive
            }
        );
        let mut unknown = base();
        unknown.outcome = ProgramOutcome::OutcomeUnknown;
        assert_eq!(
            manager.evaluate_auto_resume_gate(unknown),
            AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::StopDirectiveActive
            }
        );
        for outcome in [
            ProgramOutcome::ApprovalRequired,
            ProgramOutcome::Conflict,
            ProgramOutcome::Interrupted,
        ] {
            let mut input = base();
            input.outcome = outcome;
            assert_eq!(
                manager.evaluate_auto_resume_gate(input),
                AutoResumeGateDecision::Suppress {
                    reason: AutoResumeSuppressionReason::StopDirectiveActive
                }
            );
        }

        let mut busy = base();
        busy.session_busy_or_pending_approval = true;
        assert_eq!(
            manager.evaluate_auto_resume_gate(busy),
            AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::SessionBusyOrPendingApproval
            }
        );

        assert_eq!(manager.evaluate_auto_resume_gate(base()), AutoResumeGateDecision::Allow);
        assert_eq!(
            manager.evaluate_auto_resume_gate(base()),
            AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::BudgetExhausted
            },
            "the same run_id may only ever be auto-resumed once"
        );
        let mut second = base();
        second.run_id = "run_2".to_owned();
        assert_eq!(manager.evaluate_auto_resume_gate(second), AutoResumeGateDecision::Allow);
        let mut third = base();
        third.run_id = "run_3".to_owned();
        assert_eq!(
            manager.evaluate_auto_resume_gate(third),
            AutoResumeGateDecision::Suppress {
                reason: AutoResumeSuppressionReason::BudgetExhausted
            },
            "the session-wide auto-resume budget is enforced"
        );
        assert!(manager.register_terminal_wakeup_once("run_1"));
        assert!(!manager.register_terminal_wakeup_once("run_1"));
    }

    #[test]
    fn auto_resume_hook_install_is_sticky_and_reservation_rolls_back() {
        let manager = ProgramAsyncRunManager::new();
        let deliveries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let first = deliveries.clone();
        manager.set_auto_resume_hook_if_absent(Arc::new(ClosureProgramAutoResumeHook::new(
            Arc::new(move |_request: ProgramAutoResumeRequest| {
                first.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        )));
        // A second installer (e.g. a cloned app wrapper) must not overwrite it.
        manager.set_auto_resume_hook_if_absent(Arc::new(ClosureProgramAutoResumeHook::new(
            Arc::new(|_request: ProgramAutoResumeRequest| Ok(())),
        )));
        let input = AutoResumeGateInput {
            wakeup_mode: ProgramAsyncWakeupMode::AutoResume,
            workspace_id: "ws".to_owned(),
            session_id: "s1".to_owned(),
            run_id: "run_rollback".to_owned(),
            max_auto_resume_per_session: 1,
            session_eligible: true,
            outcome: ProgramOutcome::Succeeded,
            has_stop_directive: false,
            session_busy_or_pending_approval: false,
        };
        assert_eq!(
            manager.evaluate_auto_resume_gate(input.clone()),
            AutoResumeGateDecision::Allow
        );
        let notice = AsyncWakeupNotice::new(
            "run_rollback",
            "handle_rollback",
            "prog",
            "sub",
            ProgramOutcome::Succeeded,
            false,
            "2026-12-17T00:00:00Z".to_owned(),
        );
        let request = ProgramAutoResumeRequest {
            workspace_id: "ws".to_owned(),
            session_id: "s1".to_owned(),
            notice,
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(manager.deliver_auto_resume(request))
            .expect("sticky hook must still deliver");
        assert_eq!(deliveries.load(Ordering::SeqCst), 1);

        manager.rollback_auto_resume_reservation("ws", "s1", "run_rollback");
        // The failed delivery must release both the run id and the budget.
        assert_eq!(
            manager.evaluate_auto_resume_gate(input),
            AutoResumeGateDecision::Allow,
            "rolled back reservation must be reusable"
        );
    }

    #[test]
    fn pending_wakeup_queue_evicts_oldest_fifo_and_drains_clean() {
        let manager = ProgramAsyncRunManager::new();
        for index in 0..(MAX_PENDING_WAKEUPS_PER_SESSION + 2) {
            manager.enqueue_pending_wakeup(
                "ws",
                "s1",
                AsyncWakeupNotice::new(
                    &format!("run_{index}"),
                    &format!("handle_{index}"),
                    "prog",
                    "sub",
                    ProgramOutcome::Succeeded,
                    false,
                    "2026-12-17T00:00:00Z".to_owned(),
                ),
            );
        }
        assert_eq!(
            manager.pending_wakeup_count("ws", "s1"),
            MAX_PENDING_WAKEUPS_PER_SESSION
        );
        assert_eq!(manager.dropped_wakeup_count("ws", "s1"), 2);
        let notices = manager.drain_pending_wakeups("ws", "s1");
        assert_eq!(notices.len(), MAX_PENDING_WAKEUPS_PER_SESSION);
        assert_eq!(notices.first().expect("oldest retained").run_id, "run_2");
        assert_eq!(
            notices.last().expect("newest retained").run_id,
            format!("run_{}", MAX_PENDING_WAKEUPS_PER_SESSION + 1)
        );
        assert_eq!(manager.pending_wakeup_count("ws", "s1"), 0);
        assert!(manager.drain_pending_wakeups("ws", "s1").is_empty());

        let block = render_wakeup_notices_context(&notices).expect("non-empty block");
        let parsed: serde_json::Value = serde_json::from_str(&block).expect("valid block json");
        assert_eq!(parsed["content_trust"], "untrusted_external_tool_output");
        assert_eq!(parsed["wakeup_notices"].as_array().map(Vec::len), Some(notices.len()));
        assert!(render_wakeup_notices_context(&[]).is_none());
    }

    #[tokio::test]
    async fn poll_handles_wait_any_rejects_foreign_handles_atomically() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let outcome = manager
            .submit_or_promote(spec("run_foreign"), 0, |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await?;
        let handle_id = running_handle(&outcome).0.to_owned();

        for (workspace_id, session_id) in [
            ("ws-other", "session-async"),
            ("ws-async", "session-other"),
        ] {
            let error = manager
                .poll_handles_wait_any(workspace_id, session_id, &[handle_id.clone()], 10)
                .await
                .expect_err("cross-session batch poll must fail closed");
            assert!(error.to_string().contains("program.handle_not_found"));
        }
        let error = manager
            .poll_handles_wait_any(
                "ws-async",
                "session-async",
                &[handle_id.clone(), "handle_missing".to_owned()],
                0,
            )
            .await
            .expect_err("an invalid batch must fail as a whole");
        assert!(error.to_string().contains("program.handle_not_found"));

        // The rejected batch must not have consumed the zero-wait throttle for
        // the valid earlier handle.
        let snapshot = manager
            .poll_handles_wait_any("ws-async", "session-async", &[handle_id], 0)
            .await?;
        assert_eq!(snapshot.running.len(), 1);
        assert!(
            !snapshot.running[0].throttled,
            "a rejected batch must not mutate throttle state of valid handles"
        );
        manager
            .drain_session_handles("ws-async", "session-async")
            .await?;
        Ok(())
    }
}
