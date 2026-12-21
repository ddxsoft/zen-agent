//! Lightweight in-memory managed handles for long-running `native.shell.run`
//! calls promoted to the background (v0.31.2 design §3.1).
//!
//! Invariants:
//!
//! * handles are owned by exactly one `(workspace_id, session_id)`; any other
//!   caller gets `shell.handle_not_found`, so handles cannot be probed across
//!   sessions;
//! * only live (incomplete, non-abandoned) handles count against the session
//!   quota, and the quota is reserved *before* the child process is spawned;
//! * completed handles are retained as bounded tombstones
//!   ([`MAX_COMPLETED_SHELL_HANDLES_PER_SESSION`], oldest evicted lazily) so a
//!   late `poll` still reads the terminal result idempotently;
//! * a task that panics or is aborted drops its [`ShellHandleAbandonGuard`]:
//!   the handle is marked abandoned, its quota slot is freed immediately and
//!   `poll` fails with `shell.async_handle_lost`;
//! * every handle token is a child of the root `shutdown_token`, so
//!   [`ShellAsyncRunManager::shutdown`] cancels every live handle.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as StdMutex,
    },
    time::{Duration, Instant},
};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// A single session may keep at most this many live background shell handles.
pub(crate) const MAX_ACTIVE_SHELL_HANDLES_PER_SESSION: usize = 4;
/// Completed-but-unpolled handle tombstones retained per session.
pub(crate) const MAX_COMPLETED_SHELL_HANDLES_PER_SESSION: usize = 8;
/// Process-wide cap on completed tombstones across every session (oldest
/// evicted first) so closed sessions cannot retain previews forever.
pub(crate) const MAX_COMPLETED_SHELL_HANDLES_TOTAL: usize = 64;
/// Newest redacted `(stream, elapsed_ms, line)` progress entries kept per handle.
pub(crate) const MAX_SHELL_PROGRESS_TAIL_LINES: usize = 20;
/// Bounded per-session FIFO of undelivered `notify_only` wakeup notices.
pub(crate) const MAX_PENDING_SHELL_WAKEUPS_PER_SESSION: usize = 16;
/// Default `native.shell.poll` wait when the model omits `wait_secs`.
pub(crate) const DEFAULT_SHELL_POLL_WAIT_SECS: u64 = 10;
/// Hard ceiling for one `native.shell.poll` call.
pub(crate) const MAX_SHELL_POLL_WAIT_SECS: u64 = 30;
/// Minimum spacing between back-to-back `wait_secs = 0` polls.
pub(crate) const MIN_SHELL_POLL_ZERO_INTERVAL_MS: u64 = 1000;

/// Grace period granted to drained/cancelled handles before returning.
const DRAIN_GRACE: Duration = Duration::from_secs(5);
/// Extra grace beyond the plan wall-clock timeout before `poll` force-cancels a
/// still-running handle. The native runtime enforces the real deadline from
/// activation, so cancelling at `timeout` itself could race that timer and
/// misclassify a genuine timeout (`timed_out`/exit 124) as `interrupted`.
const POLL_TIMEOUT_CANCEL_GRACE: Duration = Duration::from_secs(5);

/// Terminal wakeup notice queued for the next user turn (`notify_only`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellWakeupNotice {
    pub handle_id: String,
    pub command_preview: String,
    pub cwd_relative: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub artifact_id: Option<String>,
    pub recorded_at: String,
}

/// Renders drained wakeup notices as an untrusted external context block.
pub(crate) fn render_shell_wakeup_notices_context(
    notices: &[ShellWakeupNotice],
) -> Option<String> {
    if notices.is_empty() {
        return None;
    }
    Some(
        serde_json::json!({
            "contract_kind": "shell_wakeup_summary/v1",
            "content_trust": "untrusted_external_tool_output",
            "wakeup_notices": notices,
        })
        .to_string(),
    )
}

/// One redacted progress line (`stdout` or `stderr`) in a handle ring buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellProgressLine {
    pub stream: String,
    pub elapsed_ms: u64,
    pub line: String,
}

/// Terminal projection published by the background shell task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellRunTerminal {
    /// `"completed" | "failed" | "timed_out" | "interrupted"`.
    pub status: String,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub artifact_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_artifacts: Option<zen_agent_domain::ProgramOutputArtifacts>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub output_artifacts_unavailable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execpolicy_family: Option<String>,
    pub error: Option<String>,
}

/// Everything the manager needs to register one background shell handle.
pub(crate) struct ShellRunSpec {
    pub workspace_id: String,
    pub session_id: String,
    pub handle_id: String,
    pub command_preview: String,
    pub cwd_relative: String,
    /// Real process start instant; `poll` reports elapsed from here.
    pub started_at: Instant,
    pub timeout: Option<Duration>,
}

/// Result of one `poll` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ShellPollResult {
    Running {
        handle_id: String,
        command_preview: String,
        cwd_relative: String,
        elapsed_ms: u64,
        progress_tail: Vec<ShellProgressLine>,
        throttled: bool,
    },
    Terminal {
        handle_id: String,
        command_preview: String,
        cwd_relative: String,
        terminal: ShellRunTerminal,
    },
}

/// One terminal handle in a `poll_batch` snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShellPollBatchCompleted {
    pub handle_id: String,
    pub command_preview: String,
    pub cwd_relative: String,
    pub terminal: ShellRunTerminal,
}

/// One still-running handle in a `poll_batch` snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShellPollBatchRunning {
    pub handle_id: String,
    pub command_preview: String,
    pub cwd_relative: String,
    pub elapsed_ms: u64,
    pub progress_tail: Vec<ShellProgressLine>,
    pub throttled: bool,
}

/// One lost (abandoned) handle in a `poll_batch` snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShellPollBatchLost {
    pub handle_id: String,
}

/// Snapshot returned by one `poll_batch` call.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ShellPollBatchSnapshot {
    pub completed: Vec<ShellPollBatchCompleted>,
    pub running: Vec<ShellPollBatchRunning>,
    /// Handles that were abandoned; reported per-row instead of failing the
    /// whole batch so healthy handles stay observable.
    pub lost: Vec<ShellPollBatchLost>,
}

/// Outcome of one `cancel_handle` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellCancelOutcome {
    /// The handle reached a terminal state (before or within the wait window).
    Terminal(ShellRunTerminal),
    /// The cancel token was signalled but the handle is still live.
    Cancelling { elapsed_ms: u64 },
}

/// Snapshot of one session handle for listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellHandleSummary {
    pub handle_id: String,
    pub command_preview: String,
    pub cwd_relative: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub completed: bool,
    /// Newest redacted progress lines retained in the handle ring buffer.
    pub progress_tail: Vec<ShellProgressLine>,
    /// Offloaded output artifact id once the handle reached a terminal state.
    pub artifact_id: Option<String>,
}

/// Terminal result published by the background task.
#[derive(Default)]
struct HandleCompletion {
    slot: StdMutex<Option<ShellRunTerminal>>,
    abandoned: AtomicBool,
    completed_at: StdMutex<Option<Instant>>,
}

impl HandleCompletion {
    fn complete(&self, terminal: ShellRunTerminal) -> bool {
        let mut slot = self
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_some() {
            return false;
        }
        *slot = Some(terminal);
        drop(slot);
        *self
            .completed_at
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
        true
    }

    fn peek(&self) -> Option<ShellRunTerminal> {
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

/// Shared state between a manager entry and the task holding the runtime.
struct HandleShared {
    completion: Arc<HandleCompletion>,
    done_tx: watch::Sender<bool>,
    progress: Arc<StdMutex<VecDeque<ShellProgressLine>>>,
    cancel: CancellationToken,
    /// Set when the manager drains this handle (session interrupt / shutdown):
    /// the finishing task must not enqueue a stale `notify_only` wakeup.
    drained: AtomicBool,
}

/// Cloneable task-side handle used by the background shell task.
#[derive(Clone)]
pub(crate) struct ShellHandleRuntime {
    handle_id: String,
    shared: Arc<HandleShared>,
}

impl ShellHandleRuntime {
    pub(crate) fn handle_id(&self) -> &str {
        &self.handle_id
    }

    /// Child token of the manager's root shutdown token; cancelling it signals
    /// the background task to interrupt the child process tree.
    pub(crate) fn cancel_token(&self) -> CancellationToken {
        self.shared.cancel.clone()
    }

    /// Publishes the terminal projection (first call wins) and wakes waiters.
    pub(crate) fn complete(&self, terminal: ShellRunTerminal) {
        if self.shared.completion.complete(terminal) {
            let _ = self.shared.done_tx.send(true);
        }
    }

    /// Pushes one already-redacted progress line, keeping the newest
    /// [`MAX_SHELL_PROGRESS_TAIL_LINES`].
    pub(crate) fn record_progress(&self, stream: &str, elapsed_ms: u64, line: &str) {
        let mut buffer = self
            .shared
            .progress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        buffer.push_back(ShellProgressLine {
            stream: stream.to_owned(),
            elapsed_ms,
            line: line.to_owned(),
        });
        while buffer.len() > MAX_SHELL_PROGRESS_TAIL_LINES {
            buffer.pop_front();
        }
    }

    /// Returns the RAII crash guard; the spawned task must hold it until it
    /// either completes the handle or ends.
    pub(crate) fn abandon_guard(&self) -> ShellHandleAbandonGuard {
        ShellHandleAbandonGuard {
            completion: Arc::clone(&self.shared.completion),
            done_tx: self.shared.done_tx.clone(),
        }
    }
}

/// Runs when the spawned task ends. Dropping it before publishing a completion
/// marks the handle abandoned (freeing the quota) and wakes any waiter.
pub(crate) struct ShellHandleAbandonGuard {
    completion: Arc<HandleCompletion>,
    done_tx: watch::Sender<bool>,
}

impl Drop for ShellHandleAbandonGuard {
    fn drop(&mut self) {
        if !self.completion.is_complete() {
            self.completion.mark_abandoned();
            let _ = self.done_tx.send(true);
        }
    }
}

/// One registered handle entry.
struct HandleEntry {
    handle_id: String,
    workspace_id: String,
    session_id: String,
    command_preview: String,
    cwd_relative: String,
    started_at: Instant,
    timeout: Option<Duration>,
    shared: Arc<HandleShared>,
    last_zero_poll_at: Option<Instant>,
}

struct ReservationEntry {
    workspace_id: String,
    session_id: String,
    cancel: CancellationToken,
    done_tx: watch::Sender<bool>,
    /// True once the owning task has spawned and holds a
    /// [`ShellReservationCompletionGuard`], so `drain_matching` must wait for
    /// the spawned child task to unwind before returning.
    spawned: bool,
}

#[derive(Default)]
struct ManagerState {
    handles: HashMap<String, HandleEntry>,
    next_reservation_id: u64,
    reservations: HashMap<u64, ReservationEntry>,
    /// Monotonic per-session drain epoch; a reservation captured before a
    /// drain cannot promote into a handle after it.
    drain_epochs: HashMap<(String, String), u64>,
    pending_wakeups: HashMap<(String, String), VecDeque<ShellWakeupNotice>>,
    dropped_wakeups: HashMap<(String, String), u64>,
}

/// Process-wide pool of lightweight in-memory background shell handles.
pub(crate) struct ShellAsyncRunManager {
    state: StdMutex<ManagerState>,
    shutdown_token: CancellationToken,
}

impl Default for ShellAsyncRunManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellAsyncRunManager {
    pub(crate) fn new() -> Self {
        Self {
            state: StdMutex::new(ManagerState::default()),
            shutdown_token: CancellationToken::new(),
        }
    }

    /// Returns whether `handle_id` matches `^sh_[A-Za-z0-9_-]{1,96}$`.
    pub(crate) fn is_valid_handle_id(handle_id: &str) -> bool {
        let Some(suffix) = handle_id.strip_prefix("sh_") else {
            return false;
        };
        !suffix.is_empty()
            && suffix.len() <= 96
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    }

    /// Builds a valid handle id (`^sh_[A-Za-z0-9_-]{1,96}$`) from an execution id.
    pub(crate) fn handle_id_for_execution(execution_id: &str) -> String {
        let sanitized: String = execution_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(93)
            .collect();
        if sanitized.is_empty() {
            "sh_exec".to_owned()
        } else {
            format!("sh_{sanitized}")
        }
    }

    /// Reserves one session quota slot before any child process is spawned.
    /// Dropping the guard releases the slot automatically unless committed.
    pub(crate) fn try_reserve_slot(
        self: &Arc<Self>,
        workspace_id: &str,
        session_id: &str,
    ) -> Result<ShellAsyncSlotReservation> {
        let key = (workspace_id.to_owned(), session_id.to_owned());
        let cancel = self.shutdown_token.child_token();
        let (done_tx, _done_rx) = watch::channel(false);
        let epoch;
        let id;
        {
            let mut state = self.lock_state();
            if self.shutdown_token.is_cancelled() {
                return Err(anyhow!("shell.async_shutdown"));
            }
            evict_completed_tombstones(&mut state, &key);
            let in_use = live_handles(&state, &key) + reserved_slots(&state, &key);
            if in_use >= MAX_ACTIVE_SHELL_HANDLES_PER_SESSION {
                return Err(anyhow!("shell.async_limit_exceeded"));
            }
            epoch = state.drain_epochs.get(&key).copied().unwrap_or(0);
            state.next_reservation_id = state.next_reservation_id.wrapping_add(1);
            id = state.next_reservation_id;
            state.reservations.insert(
                id,
                ReservationEntry {
                    workspace_id: workspace_id.to_owned(),
                    session_id: session_id.to_owned(),
                    cancel: cancel.clone(),
                    done_tx,
                    spawned: false,
                },
            );
        }
        Ok(ShellAsyncSlotReservation {
            manager: Arc::clone(self),
            id,
            key,
            epoch,
            cancel,
            released: false,
        })
    }

    /// Registers a live background handle, converting the caller's slot
    /// reservation into an active handle (never releasing it).
    pub(crate) fn register_handle(
        self: &Arc<Self>,
        mut reservation: ShellAsyncSlotReservation,
        spec: ShellRunSpec,
    ) -> Result<ShellHandleRuntime> {
        let key = (spec.workspace_id.clone(), spec.session_id.clone());
        if reservation.key != key {
            return Err(anyhow!("shell.handle_not_found"));
        }
        let mut state = self.lock_state();
        if self.shutdown_token.is_cancelled() {
            return Err(anyhow!("shell.async_shutdown"));
        }
        if state.drain_epochs.get(&key).copied().unwrap_or(0) != reservation.epoch {
            return Err(anyhow!("shell.async_drained"));
        }
        evict_completed_tombstones(&mut state, &key);
        if state.handles.contains_key(&spec.handle_id) {
            return Err(anyhow!("shell.input_invalid"));
        }
        // Convert the reservation into the live handle slot: the count stays
        // the same (one reserved slot becomes one live handle) and the guard
        // must never release it a second time.
        state.reservations.remove(&reservation.id);
        reservation.mark_committed();
        let (done_tx, _done_rx) = watch::channel(false);
        let shared = Arc::new(HandleShared {
            completion: Arc::new(HandleCompletion::default()),
            done_tx,
            progress: Arc::new(StdMutex::new(VecDeque::new())),
            cancel: reservation.cancel.clone(),
            drained: AtomicBool::new(false),
        });
        state.handles.insert(
            spec.handle_id.clone(),
            HandleEntry {
                handle_id: spec.handle_id.clone(),
                workspace_id: spec.workspace_id,
                session_id: spec.session_id,
                command_preview: spec.command_preview,
                cwd_relative: spec.cwd_relative,
                started_at: spec.started_at,
                timeout: spec.timeout,
                shared: Arc::clone(&shared),
                last_zero_poll_at: None,
            },
        );
        Ok(ShellHandleRuntime {
            handle_id: spec.handle_id,
            shared,
        })
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, ManagerState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Waits up to `wait_secs` for one handle to finish.
    pub(crate) async fn poll_handle(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_id: &str,
        wait_secs: u64,
    ) -> Result<ShellPollResult> {
        let wait_secs = wait_secs.min(MAX_SHELL_POLL_WAIT_SECS);
        let mut throttle = None;
        let (completion, mut done_rx);
        {
            let mut state = self.lock_state();
            let key = (workspace_id.to_owned(), session_id.to_owned());
            evict_completed_tombstones(&mut state, &key);
            let entry = state
                .handles
                .get_mut(handle_id)
                .ok_or_else(|| anyhow!("shell.handle_not_found"))?;
            if entry.workspace_id != workspace_id || entry.session_id != session_id {
                return Err(anyhow!("shell.handle_not_found"));
            }
            if wait_secs == 0 {
                let minimum = Duration::from_millis(MIN_SHELL_POLL_ZERO_INTERVAL_MS);
                if let Some(last) = entry.last_zero_poll_at {
                    let elapsed = last.elapsed();
                    if elapsed < minimum {
                        throttle = Some(minimum - elapsed);
                    }
                }
                entry.last_zero_poll_at = Some(Instant::now() + throttle.unwrap_or_default());
            }
            completion = Arc::clone(&entry.shared.completion);
            done_rx = entry.shared.done_tx.subscribe();
        }
        if completion.is_abandoned() {
            self.remove_lost_handle(workspace_id, session_id, handle_id);
            return Err(anyhow!("shell.async_handle_lost: handle_id={handle_id}"));
        }
        if let Some(delay) = throttle {
            // The throttle wait is wakeable: a handle completing inside the
            // cooldown window returns its terminal state immediately.
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = wait_until_done(&mut done_rx) => {}
            }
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
                return Err(anyhow!("shell.handle_not_found"));
            };
            if entry.workspace_id != workspace_id || entry.session_id != session_id {
                return Err(anyhow!("shell.handle_not_found"));
            }
            if entry.shared.completion.is_abandoned() {
                PollSnapshot::Lost
            } else if let Some(terminal) = entry.shared.completion.peek() {
                PollSnapshot::Terminal {
                    command_preview: entry.command_preview.clone(),
                    cwd_relative: entry.cwd_relative.clone(),
                    terminal,
                }
            } else {
                let elapsed = entry.started_at.elapsed();
                // Delayed safety net only: leave timeout classification to the
                // native wall clock so a poll near the deadline cannot turn a
                // genuine `timed_out` (exit 124) into a cancelling interrupt.
                if entry
                    .timeout
                    .is_some_and(|timeout| elapsed > timeout + POLL_TIMEOUT_CANCEL_GRACE)
                {
                    entry.shared.cancel.cancel();
                }
                PollSnapshot::Running {
                    command_preview: entry.command_preview.clone(),
                    cwd_relative: entry.cwd_relative.clone(),
                    elapsed_ms: elapsed_ms(entry.started_at),
                    progress_tail: progress_tail_of(&entry.shared.progress),
                }
            }
        };

        match snapshot {
            PollSnapshot::Lost => {
                self.remove_lost_handle(workspace_id, session_id, handle_id);
                Err(anyhow!("shell.async_handle_lost: handle_id={handle_id}"))
            }
            PollSnapshot::Terminal {
                command_preview,
                cwd_relative,
                terminal,
            } => Ok(ShellPollResult::Terminal {
                handle_id: handle_id.to_owned(),
                command_preview,
                cwd_relative,
                terminal,
            }),
            PollSnapshot::Running {
                command_preview,
                cwd_relative,
                elapsed_ms,
                progress_tail,
            } => Ok(ShellPollResult::Running {
                handle_id: handle_id.to_owned(),
                command_preview,
                cwd_relative,
                elapsed_ms,
                progress_tail,
                throttled: throttle.is_some(),
            }),
        }
    }

    /// Waits up to `wait_secs` until any of the owned handles finishes.
    pub(crate) async fn poll_batch(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_ids: &[String],
        wait_secs: u64,
    ) -> Result<ShellPollBatchSnapshot> {
        if handle_ids.is_empty() {
            return Err(anyhow!("shell.input_invalid"));
        }
        // Dedupe preserving caller order so repeated ids never duplicate rows or
        // double-charge the zero-wait poll throttle.
        let mut seen = HashSet::new();
        let unique_ids: Vec<String> = handle_ids
            .iter()
            .filter(|handle_id| seen.insert((*handle_id).clone()))
            .cloned()
            .collect();
        let handle_ids = unique_ids.as_slice();
        let wait_secs = wait_secs.min(MAX_SHELL_POLL_WAIT_SECS);
        let mut throttle_delay: Option<Duration> = None;
        let mut throttled = HashMap::new();
        let mut done_receivers: Vec<watch::Receiver<bool>> =
            Vec::with_capacity(handle_ids.len());
        {
            let mut state = self.lock_state();
            let key = (workspace_id.to_owned(), session_id.to_owned());
            evict_completed_tombstones(&mut state, &key);
            for handle_id in handle_ids {
                let entry = state
                    .handles
                    .get(handle_id)
                    .ok_or_else(|| anyhow!("shell.handle_not_found"))?;
                if entry.workspace_id != workspace_id || entry.session_id != session_id {
                    return Err(anyhow!("shell.handle_not_found"));
                }
            }
            for handle_id in handle_ids {
                let entry = state
                    .handles
                    .get_mut(handle_id)
                    .expect("every handle id was validated above");
                let mut handle_delay = Duration::ZERO;
                if wait_secs == 0 {
                    let minimum = Duration::from_millis(MIN_SHELL_POLL_ZERO_INTERVAL_MS);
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
                done_receivers.push(entry.shared.done_tx.subscribe());
            }
        }
        if let Some(delay) = throttle_delay {
            select_done_or_sleep(&mut done_receivers, delay).await;
        }

        let (first_snapshot, has_terminal) = self
            .snapshot_poll_batch(workspace_id, session_id, handle_ids, &throttled)?;
        if has_terminal || wait_secs == 0 {
            return Ok(first_snapshot);
        }

        select_done_or_sleep(&mut done_receivers, Duration::from_secs(wait_secs)).await;

        let (snapshot, _) = self
            .snapshot_poll_batch(workspace_id, session_id, handle_ids, &throttled)?;
        Ok(snapshot)
    }

    fn snapshot_poll_batch(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_ids: &[String],
        throttled: &HashMap<String, bool>,
    ) -> Result<(ShellPollBatchSnapshot, bool)> {
        let mut snapshot = ShellPollBatchSnapshot::default();
        let mut lost = Vec::new();
        let mut has_terminal = false;
        {
            let state = self.lock_state();
            for handle_id in handle_ids {
                let Some(entry) = state.handles.get(handle_id) else {
                    return Err(anyhow!("shell.handle_not_found"));
                };
                if entry.workspace_id != workspace_id || entry.session_id != session_id {
                    return Err(anyhow!("shell.handle_not_found"));
                }
                if entry.shared.completion.is_abandoned() {
                    lost.push(handle_id.clone());
                    snapshot.lost.push(ShellPollBatchLost {
                        handle_id: handle_id.clone(),
                    });
                    continue;
                }
                if let Some(terminal) = entry.shared.completion.peek() {
                    has_terminal = true;
                    snapshot.completed.push(ShellPollBatchCompleted {
                        handle_id: handle_id.clone(),
                        command_preview: entry.command_preview.clone(),
                        cwd_relative: entry.cwd_relative.clone(),
                        terminal,
                    });
                } else {
                    snapshot.running.push(ShellPollBatchRunning {
                        handle_id: handle_id.clone(),
                        command_preview: entry.command_preview.clone(),
                        cwd_relative: entry.cwd_relative.clone(),
                        elapsed_ms: elapsed_ms(entry.started_at),
                        progress_tail: progress_tail_of(&entry.shared.progress),
                        throttled: throttled.get(handle_id).copied().unwrap_or(false),
                    });
                }
            }
        }
        if !lost.is_empty() {
            // A lost handle is terminal for wait_any purposes; healthy rows in
            // the same batch stay in the snapshot instead of failing the call.
            has_terminal = true;
            for handle_id in &lost {
                self.remove_lost_handle(workspace_id, session_id, handle_id);
            }
        }
        Ok((snapshot, has_terminal))
    }

    /// Signals a graceful interrupt and reports what the handle became.
    pub(crate) async fn cancel_handle(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_id: &str,
        wait_secs: u64,
    ) -> Result<ShellCancelOutcome> {
        self.cancel_handle_with_wait_cancel(workspace_id, session_id, handle_id, wait_secs, None)
            .await
    }

    /// Signals a graceful interrupt (always firing the child cancel token) and
    /// optionally yields the bounded post-signal wait when `wait_cancel` fires.
    pub(crate) async fn cancel_handle_with_wait_cancel(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_id: &str,
        wait_secs: u64,
        wait_cancel: Option<&CancellationToken>,
    ) -> Result<ShellCancelOutcome> {
        let wait_secs = wait_secs.min(zen_agent_domain::MAX_SHELL_CANCEL_WAIT_SECS);
        let (completion, mut done_rx, token, started_at) = {
            let mut state = self.lock_state();
            let key = (workspace_id.to_owned(), session_id.to_owned());
            evict_completed_tombstones(&mut state, &key);
            let Some(entry) = state.handles.get(handle_id) else {
                return Err(anyhow!("shell.handle_not_found"));
            };
            if entry.workspace_id != workspace_id || entry.session_id != session_id {
                return Err(anyhow!("shell.handle_not_found"));
            }
            (
                Arc::clone(&entry.shared.completion),
                entry.shared.done_tx.subscribe(),
                entry.shared.cancel.clone(),
                entry.started_at,
            )
        };
        if let Some(terminal) = completion.peek() {
            return Ok(ShellCancelOutcome::Terminal(terminal));
        }
        if completion.is_abandoned() {
            self.remove_lost_handle(workspace_id, session_id, handle_id);
            return Err(anyhow!("shell.async_handle_lost: handle_id={handle_id}"));
        }
        token.cancel();
        if wait_secs > 0 {
            match wait_cancel {
                Some(turn_cancel) => {
                    tokio::select! {
                        biased;
                        _ = turn_cancel.cancelled() => {
                            return Err(anyhow!("turn.cancelled"));
                        }
                        _ = tokio::time::timeout(
                            Duration::from_secs(wait_secs),
                            wait_until_done(&mut done_rx),
                        ) => {}
                    }
                }
                None => {
                    let _ = tokio::time::timeout(
                        Duration::from_secs(wait_secs),
                        wait_until_done(&mut done_rx),
                    )
                    .await;
                }
            }
        }
        if let Some(terminal) = completion.peek() {
            return Ok(ShellCancelOutcome::Terminal(terminal));
        }
        if completion.is_abandoned() {
            self.remove_lost_handle(workspace_id, session_id, handle_id);
            return Err(anyhow!("shell.async_handle_lost: handle_id={handle_id}"));
        }
        Ok(ShellCancelOutcome::Cancelling {
            elapsed_ms: elapsed_ms(started_at),
        })
    }

    /// Lists every retained handle (live and tombstone) owned by one session.
    pub(crate) fn list_session_handles(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> Vec<ShellHandleSummary> {
        let mut state = self.lock_state();
        evict_completed_tombstones(
            &mut state,
            &(workspace_id.to_owned(), session_id.to_owned()),
        );
        let mut entries: Vec<&HandleEntry> = state
            .handles
            .values()
            .filter(|entry| {
                entry.workspace_id == workspace_id
                    && entry.session_id == session_id
                    // Abandoned handles are terminal failures reported through
                    // `shell.async_handle_lost` on poll; listing them as live
                    // rows would keep a dead handle in the active workbench view.
                    && !entry.shared.completion.is_abandoned()
            })
            .collect();
        entries.sort_by_key(|entry| (entry.started_at, entry.handle_id.clone()));
        entries
            .into_iter()
            .map(|entry| {
                let terminal = entry.shared.completion.peek();
                let status = match &terminal {
                    Some(terminal) => terminal.status.clone(),
                    None => "running".to_owned(),
                };
                ShellHandleSummary {
                    handle_id: entry.handle_id.clone(),
                    command_preview: entry.command_preview.clone(),
                    cwd_relative: entry.cwd_relative.clone(),
                    status,
                    exit_code: terminal.as_ref().and_then(|terminal| terminal.exit_code),
                    elapsed_ms: terminal
                        .as_ref()
                        .map_or_else(|| elapsed_ms(entry.started_at), |t| t.elapsed_ms),
                    completed: terminal.is_some(),
                    progress_tail: progress_tail_of(&entry.shared.progress),
                    artifact_id: terminal.and_then(|terminal| terminal.artifact_id),
                }
            })
            .collect()
    }

    /// Cancels and waits for every live handle owned by one session; retained
    /// tombstones of that session are dropped too.
    pub(crate) async fn drain_session_handles(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> Result<usize> {
        self.bump_drain_epoch(&(workspace_id.to_owned(), session_id.to_owned()));
        self.drain_matching(|ws, sess| ws == workspace_id && sess == session_id)
            .await
    }

    fn bump_drain_epoch(&self, key: &(String, String)) {
        let mut state = self.lock_state();
        *state.drain_epochs.entry(key.clone()).or_insert(0) += 1;
    }

    /// Cancels and waits for every live handle in the process.
    pub(crate) async fn shutdown(&self) -> Result<()> {
        // Cancelling the root token also cancels every child handle token.
        self.shutdown_token.cancel();
        self.drain_matching(|_, _| true).await?;
        Ok(())
    }

    /// Pushes one notice into the bounded per-session FIFO, evicting the oldest.
    /// Test seam only: production enqueue goes through
    /// [`Self::enqueue_pending_wakeup_for_handle`], which is drain-aware.
    #[cfg(test)]
    pub(crate) fn enqueue_pending_wakeup(
        &self,
        workspace_id: &str,
        session_id: &str,
        notice: ShellWakeupNotice,
    ) {
        let mut state = self.lock_state();
        push_pending_wakeup(
            &mut state,
            (workspace_id.to_owned(), session_id.to_owned()),
            notice,
        );
    }

    /// Enqueues a terminal wakeup notice only when `handle_id` is still a
    /// registered, non-drained handle of the session. Presence and drain state
    /// are checked under the same state lock used by `drain_matching`, so a
    /// concurrent session drain/shutdown either observes the notice and purges
    /// it or makes this call return `false` — no stale `notify_only` notice can
    /// survive for an interrupted session.
    pub(crate) fn enqueue_pending_wakeup_for_handle(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_id: &str,
        notice: ShellWakeupNotice,
    ) -> bool {
        let mut state = self.lock_state();
        let active = state.handles.get(handle_id).is_some_and(|entry| {
            entry.workspace_id == workspace_id
                && entry.session_id == session_id
                && !entry.shared.drained.load(Ordering::SeqCst)
        });
        if !active {
            return false;
        }
        push_pending_wakeup(
            &mut state,
            (workspace_id.to_owned(), session_id.to_owned()),
            notice,
        );
        true
    }

    /// Drains and clears every pending wakeup notice for the session.
    pub(crate) fn drain_pending_wakeups(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> Vec<ShellWakeupNotice> {
        let mut state = self.lock_state();
        let key = (workspace_id.to_owned(), session_id.to_owned());
        state.dropped_wakeups.remove(&key);
        state
            .pending_wakeups
            .remove(&key)
            .map(|queue| queue.into_iter().collect())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn dropped_wakeup_count(&self, workspace_id: &str, session_id: &str) -> u64 {
        self.lock_state()
            .dropped_wakeups
            .get(&(workspace_id.to_owned(), session_id.to_owned()))
            .copied()
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub(crate) fn pending_wakeup_count(&self, workspace_id: &str, session_id: &str) -> usize {
        self.lock_state()
            .pending_wakeups
            .get(&(workspace_id.to_owned(), session_id.to_owned()))
            .map_or(0, VecDeque::len)
    }

    #[cfg(test)]
    pub(crate) fn active_handle_count(&self, workspace_id: &str, session_id: &str) -> usize {
        let state = self.lock_state();
        live_handles(
            &state,
            &(workspace_id.to_owned(), session_id.to_owned()),
        )
    }

    #[cfg(test)]
    pub(crate) fn completed_handle_count(&self, workspace_id: &str, session_id: &str) -> usize {
        let mut state = self.lock_state();
        let key = (workspace_id.to_owned(), session_id.to_owned());
        evict_completed_tombstones(&mut state, &key);
        state
            .handles
            .values()
            .filter(|entry| {
                entry.workspace_id == workspace_id
                    && entry.session_id == session_id
                    && entry.shared.completion.is_complete()
            })
            .count()
    }

    async fn drain_matching<F>(&self, matches: F) -> Result<usize>
    where
        F: Fn(&str, &str) -> bool,
    {
        self.drain_matching_with_grace(matches, DRAIN_GRACE).await
    }

    async fn drain_matching_with_grace<F>(&self, matches: F, grace: Duration) -> Result<usize>
    where
        F: Fn(&str, &str) -> bool,
    {
        let (unspawned_cancels, live): (
            Vec<CancellationToken>,
            Vec<(CancellationToken, watch::Receiver<bool>)>,
        ) = {
            let mut state = self.lock_state();
            let selected: Vec<String> = state
                .handles
                .iter()
                .filter(|(_, entry)| matches(&entry.workspace_id, &entry.session_id))
                .map(|(handle_id, _)| handle_id.clone())
                .collect();
            let mut live = Vec::new();
            let mut removed: HashMap<(String, String), Vec<String>> = HashMap::new();
            for handle_id in selected {
                if let Some(entry) = state.handles.remove(&handle_id) {
                    removed
                        .entry((entry.workspace_id.clone(), entry.session_id.clone()))
                        .or_default()
                        .push(handle_id);
                    if !entry.shared.completion.is_complete()
                        && !entry.shared.completion.is_abandoned()
                    {
                        entry.shared.drained.store(true, Ordering::SeqCst);
                        live.push((
                            entry.shared.cancel.clone(),
                            entry.shared.done_tx.subscribe(),
                        ));
                    }
                }
            }
            // Also cancel and wait for any pre-promotion reservations whose
            // child task has already been spawned.
            let selected_reservations: Vec<u64> = state
                .reservations
                .iter()
                .filter(|(_, entry)| matches(&entry.workspace_id, &entry.session_id))
                .map(|(id, _)| *id)
                .collect();
            let mut unspawned_cancels = Vec::new();
            for id in selected_reservations {
                if let Some(entry) = state.reservations.remove(&id) {
                    if entry.spawned && !*entry.done_tx.borrow() {
                        live.push((entry.cancel, entry.done_tx.subscribe()));
                    } else {
                        unspawned_cancels.push(entry.cancel);
                    }
                }
            }
            // Purge pending notices belonging to drained handles so an
            // interrupt/shutdown never leaves a stale `notify_only` wakeup for
            // the next prompt.
            for (key, handle_ids) in removed {
                if let Some(queue) = state.pending_wakeups.get_mut(&key) {
                    queue.retain(|notice| !handle_ids.contains(&notice.handle_id));
                }
            }
            (unspawned_cancels, live)
        };
        for token in unspawned_cancels {
            token.cancel();
        }
        if live.is_empty() {
            return Ok(0);
        }
        let count = live.len();
        for (token, _) in &live {
            token.cancel();
        }
        let deadline = Instant::now() + grace;
        let mut unterminated = 0usize;
        for (_, mut done_rx) in live {
            if *done_rx.borrow_and_update() {
                continue;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                unterminated += 1;
                continue;
            }
            match tokio::time::timeout(remaining, wait_until_done(&mut done_rx)).await {
                Ok(_) => {}
                Err(_) => unterminated += 1,
            }
        }
        if unterminated > 0 {
            return Err(anyhow!(
                "shell.async_shutdown_unterminated: handles={unterminated}"
            ));
        }
        Ok(count)
    }

    /// Removes a lost (abandoned) handle after verifying session ownership.
    fn remove_lost_handle(&self, workspace_id: &str, session_id: &str, handle_id: &str) {
        let mut state = self.lock_state();
        let owned = state.handles.get(handle_id).is_some_and(|entry| {
            entry.workspace_id == workspace_id && entry.session_id == session_id
        });
        if owned {
            state.handles.remove(handle_id);
        }
    }
}

/// Signals `drain_matching` when a spawned pre-promotion shell task has unwound.
pub(crate) struct ShellReservationCompletionGuard {
    done_tx: watch::Sender<bool>,
}

impl Drop for ShellReservationCompletionGuard {
    fn drop(&mut self) {
        let _ = self.done_tx.send(true);
    }
}

/// Owned pre-spawn quota reservation; dropping it releases the slot.
pub(crate) struct ShellAsyncSlotReservation {
    manager: Arc<ShellAsyncRunManager>,
    id: u64,
    key: (String, String),
    epoch: u64,
    cancel: CancellationToken,
    released: bool,
}

impl std::fmt::Debug for ShellAsyncSlotReservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellAsyncSlotReservation")
            .field("id", &self.id)
            .field("key", &self.key)
            .field("released", &self.released)
            .finish()
    }
}

impl ShellAsyncSlotReservation {
    /// Child token of the manager's root shutdown token; reused unchanged as the
    /// promoted handle's cancel token.
    pub(crate) fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    /// Marks this reservation as backing a live spawned child task and returns
    /// the RAII guard that signals task exit to `drain_session_handles` / `shutdown`.
    pub(crate) fn arm_completion_guard(&self) -> ShellReservationCompletionGuard {
        let mut state = self
            .manager
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let done_tx = if let Some(entry) = state.reservations.get_mut(&self.id) {
            entry.spawned = true;
            entry.done_tx.clone()
        } else {
            // Already drained/removed concurrently; return an already-signalled sender.
            watch::channel(true).0
        };
        ShellReservationCompletionGuard { done_tx }
    }

    fn mark_committed(&mut self) {
        self.released = true;
    }
}

impl Drop for ShellAsyncSlotReservation {
    fn drop(&mut self) {
        if !self.released {
            let mut state = self
                .manager
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.reservations.remove(&self.id);
        }
    }
}

/// One poll observation, decided under the pool lock but acted on outside it.
enum PollSnapshot {
    Lost,
    Terminal {
        command_preview: String,
        cwd_relative: String,
        terminal: ShellRunTerminal,
    },
    Running {
        command_preview: String,
        cwd_relative: String,
        elapsed_ms: u64,
        progress_tail: Vec<ShellProgressLine>,
    },
}

fn elapsed_ms(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn progress_tail_of(
    progress: &StdMutex<VecDeque<ShellProgressLine>>,
) -> Vec<ShellProgressLine> {
    progress
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .cloned()
        .collect()
}

/// Pushes one wakeup notice into the bounded per-session FIFO, evicting the
/// oldest entries beyond [`MAX_PENDING_SHELL_WAKEUPS_PER_SESSION`].
fn push_pending_wakeup(
    state: &mut ManagerState,
    key: (String, String),
    notice: ShellWakeupNotice,
) {
    let mut evicted = 0u64;
    {
        let queue = state.pending_wakeups.entry(key.clone()).or_default();
        queue.push_back(notice);
        while queue.len() > MAX_PENDING_SHELL_WAKEUPS_PER_SESSION {
            queue.pop_front();
            evicted += 1;
        }
    }
    if evicted > 0 {
        *state.dropped_wakeups.entry(key).or_insert(0) += evicted;
    }
}

fn live_handles(state: &ManagerState, key: &(String, String)) -> usize {
    state
        .handles
        .values()
        .filter(|entry| {
            entry.workspace_id == key.0
                && entry.session_id == key.1
                && !entry.shared.completion.is_complete()
                && !entry.shared.completion.is_abandoned()
        })
        .count()
}

fn reserved_slots(state: &ManagerState, key: &(String, String)) -> usize {
    state
        .reservations
        .values()
        .filter(|entry| entry.workspace_id == key.0 && entry.session_id == key.1)
        .count()
}

/// Evicts the oldest completed tombstones of one session beyond
/// [`MAX_COMPLETED_SHELL_HANDLES_PER_SESSION`], then the oldest tombstones
/// process-wide beyond [`MAX_COMPLETED_SHELL_HANDLES_TOTAL`].
fn evict_completed_tombstones(state: &mut ManagerState, key: &(String, String)) {
    let mut completed: Vec<(String, Instant)> = state
        .handles
        .iter()
        .filter(|(_, entry)| entry.workspace_id == key.0 && entry.session_id == key.1)
        .filter_map(|(handle_id, entry)| {
            entry
                .shared
                .completion
                .completed_at()
                .map(|completed_at| (handle_id.clone(), completed_at))
        })
        .collect();
    if completed.len() > MAX_COMPLETED_SHELL_HANDLES_PER_SESSION {
        completed.sort_by_key(|(_, completed_at)| *completed_at);
        let excess = completed.len() - MAX_COMPLETED_SHELL_HANDLES_PER_SESSION;
        for (handle_id, _) in completed.into_iter().take(excess) {
            state.handles.remove(&handle_id);
        }
    }
    let mut global: Vec<(String, Instant)> = state
        .handles
        .iter()
        .filter_map(|(handle_id, entry)| {
            entry
                .shared
                .completion
                .completed_at()
                .map(|completed_at| (handle_id.clone(), completed_at))
        })
        .collect();
    if global.len() > MAX_COMPLETED_SHELL_HANDLES_TOTAL {
        global.sort_by_key(|(_, completed_at)| *completed_at);
        let excess = global.len() - MAX_COMPLETED_SHELL_HANDLES_TOTAL;
        for (handle_id, _) in global.into_iter().take(excess) {
            state.handles.remove(&handle_id);
        }
    }
}

/// Resolves once the completion flag flips. Returns `false` when the sender
/// disappeared without signalling completion.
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

/// Waits until `delay` elapses or any handle signals completion.
async fn select_done_or_sleep(
    done_receivers: &mut [watch::Receiver<bool>],
    delay: Duration,
) {
    let mut waiters: Vec<futures::future::BoxFuture<'_, ()>> = done_receivers
        .iter_mut()
        .map(|done_rx| -> futures::future::BoxFuture<'_, ()> {
            Box::pin(async move {
                let _ = wait_until_done(done_rx).await;
            })
        })
        .collect();
    let sleep = tokio::time::sleep(delay);
    waiters.push(Box::pin(async move {
        sleep.await;
    }));
    let _ = futures::future::select_all(waiters).await;
}

#[cfg(test)]
mod tests {
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    use super::*;

    fn spec(ws: &str, session: &str, handle_id: &str) -> ShellRunSpec {
        ShellRunSpec {
            workspace_id: ws.to_owned(),
            session_id: session.to_owned(),
            handle_id: handle_id.to_owned(),
            command_preview: "echo ok".to_owned(),
            cwd_relative: ".".to_owned(),
            started_at: Instant::now(),
            timeout: None,
        }
    }

    fn completed_terminal(elapsed_ms: u64) -> ShellRunTerminal {
        ShellRunTerminal {
            status: "completed".to_owned(),
            exit_code: Some(0),
            elapsed_ms,
            stdout: "ok\n".to_owned(),
            stderr: String::new(),
            artifact_id: None,
            output_artifacts: None,
            output_artifacts_unavailable: false,
            execpolicy_family: None,
            error: None,
        }
    }

    fn interrupted_terminal() -> ShellRunTerminal {
        ShellRunTerminal {
            status: "interrupted".to_owned(),
            exit_code: None,
            elapsed_ms: 5,
            stdout: String::new(),
            stderr: String::new(),
            artifact_id: None,
            output_artifacts: None,
            output_artifacts_unavailable: false,
            execpolicy_family: None,
            error: None,
        }
    }

    fn register(
        manager: &Arc<ShellAsyncRunManager>,
        ws: &str,
        session: &str,
        handle_id: &str,
    ) -> ShellHandleRuntime {
        let reservation = manager
            .try_reserve_slot(ws, session)
            .expect("reserve slot");
        manager
            .register_handle(reservation, spec(ws, session, handle_id))
            .expect("register handle")
    }

    fn notice(index: usize) -> ShellWakeupNotice {
        ShellWakeupNotice {
            handle_id: format!("sh_{index}"),
            command_preview: "echo ok".to_owned(),
            cwd_relative: ".".to_owned(),
            status: "completed".to_owned(),
            exit_code: Some(0),
            elapsed_ms: 10,
            artifact_id: None,
            recorded_at: "2026-12-21T00:00:00Z".to_owned(),
        }
    }

    #[tokio::test]
    async fn reserve_slot_enforces_4_active_limit_before_spawn_and_releases_on_drop() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let mut reservations = Vec::new();
        for _ in 0..MAX_ACTIVE_SHELL_HANDLES_PER_SESSION {
            reservations.push(
                manager
                    .try_reserve_slot("ws", "s1")
                    .expect("slot within quota"),
            );
        }
        let fifth = manager.try_reserve_slot("ws", "s1").expect_err("fifth rejected");
        assert!(
            fifth.to_string().contains("shell.async_limit_exceeded"),
            "unexpected error: {fifth:#}"
        );
        // Dropping the guard releases the slot immediately, before any spawn.
        drop(reservations.pop());
        assert!(manager.try_reserve_slot("ws", "s1").is_ok());
        // Reservations are per session: another session still has its own quota.
        assert!(manager.try_reserve_slot("ws", "s2").is_ok());
    }

    #[tokio::test]
    async fn cross_session_poll_and_cancel_return_handle_not_found() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let _runtime = register(&manager, "ws", "s1", "sh_one");

        let wrong_session = manager
            .poll_handle("ws", "s2", "sh_one", 0)
            .await
            .expect_err("cross-session poll rejected");
        assert!(wrong_session.to_string().contains("shell.handle_not_found"));

        let wrong_workspace = manager
            .poll_handle("ws-other", "s1", "sh_one", 0)
            .await
            .expect_err("cross-workspace poll rejected");
        assert!(wrong_workspace.to_string().contains("shell.handle_not_found"));

        let wrong_cancel = manager
            .cancel_handle("ws", "s2", "sh_one", 0)
            .await
            .expect_err("cross-session cancel rejected");
        assert!(wrong_cancel.to_string().contains("shell.handle_not_found"));

        let wrong_batch = manager
            .poll_batch("ws", "s2", &["sh_one".to_owned()], 0)
            .await
            .expect_err("cross-session batch rejected");
        assert!(wrong_batch.to_string().contains("shell.handle_not_found"));

        let unknown = manager
            .poll_handle("ws", "s1", "sh_missing", 0)
            .await
            .expect_err("unknown handle rejected");
        assert!(unknown.to_string().contains("shell.handle_not_found"));
    }

    #[tokio::test]
    async fn completed_tombstones_cap_at_8_and_poll_is_idempotent() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        for index in 0..10 {
            let runtime = register(&manager, "ws", "s1", &format!("sh_{index}"));
            runtime.complete(completed_terminal(index as u64));
        }
        assert_eq!(
            manager.completed_handle_count("ws", "s1"),
            MAX_COMPLETED_SHELL_HANDLES_PER_SESSION
        );
        // Oldest two were evicted; the newest eight remain pollable.
        for evicted in ["sh_0", "sh_1"] {
            let error = manager
                .poll_handle("ws", "s1", evicted, 0)
                .await
                .expect_err("evicted tombstone is gone");
            assert!(error.to_string().contains("shell.handle_not_found"));
        }
        for retained in ["sh_2", "sh_9"] {
            let first = manager
                .poll_handle("ws", "s1", retained, 0)
                .await
                .expect("tombstone poll");
            let second = manager
                .poll_handle("ws", "s1", retained, 0)
                .await
                .expect("idempotent poll");
            assert_eq!(first, second, "tombstone poll must be idempotent");
            match first {
                ShellPollResult::Terminal { terminal, .. } => {
                    assert_eq!(terminal.status, "completed");
                    assert_eq!(terminal.exit_code, Some(0));
                }
                other => panic!("expected terminal, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn wait_any_batch_poll_wakes_immediately_when_first_handle_finishes() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let runtime_a = register(&manager, "ws", "s1", "sh_a");
        let _runtime_b = register(&manager, "ws", "s1", "sh_b");
        let spawned = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            runtime_a.complete(completed_terminal(50));
        });

        let started = Instant::now();
        let snapshot = manager
            .poll_batch(
                "ws",
                "s1",
                &["sh_a".to_owned(), "sh_b".to_owned()],
                5,
            )
            .await
            .expect("batch poll");
        let elapsed = started.elapsed();
        spawned.await.expect("task joins");
        assert!(
            elapsed < Duration::from_millis(1500),
            "wait_any must wake immediately, took {elapsed:?}"
        );
        let completed_ids: Vec<&str> = snapshot
            .completed
            .iter()
            .map(|row| row.handle_id.as_str())
            .collect();
        let running_ids: Vec<&str> = snapshot
            .running
            .iter()
            .map(|row| row.handle_id.as_str())
            .collect();
        assert_eq!(completed_ids, vec!["sh_a"]);
        assert_eq!(running_ids, vec!["sh_b"]);
        assert_eq!(snapshot.completed[0].terminal.status, "completed");
    }

    #[tokio::test]
    async fn poll_zero_wait_throttled_deterministically_and_wakeable_on_completion() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let _runtime = register(&manager, "ws", "s1", "sh_spin");
        let first = manager
            .poll_handle("ws", "s1", "sh_spin", 0)
            .await
            .expect("first zero poll");
        match first {
            ShellPollResult::Running { throttled, .. } => assert!(!throttled),
            other => panic!("expected running, got {other:?}"),
        }
        let started = Instant::now();
        let second = manager
            .poll_handle("ws", "s1", "sh_spin", 0)
            .await
            .expect("second zero poll");
        let waited = started.elapsed();
        match second {
            ShellPollResult::Running { throttled, .. } => assert!(
                throttled,
                "back-to-back zero-wait poll must report throttled=true"
            ),
            other => panic!("expected running, got {other:?}"),
        }
        assert!(
            waited >= Duration::from_millis(MIN_SHELL_POLL_ZERO_INTERVAL_MS - 100),
            "throttle must wait the cooldown window, waited {waited:?}"
        );

        // A throttled zero-wait poll wakes early when the handle completes.
        let manager = Arc::new(ShellAsyncRunManager::new());
        let runtime = register(&manager, "ws", "s1", "sh_wake");
        let _ = manager
            .poll_handle("ws", "s1", "sh_wake", 0)
            .await
            .expect("first zero poll");
        let spawned = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            runtime.complete(completed_terminal(50));
        });
        let started = Instant::now();
        let woke = manager
            .poll_handle("ws", "s1", "sh_wake", 0)
            .await
            .expect("throttled zero poll");
        let waited = started.elapsed();
        spawned.await.expect("task joins");
        match woke {
            ShellPollResult::Terminal { terminal, .. } => {
                assert_eq!(terminal.status, "completed");
            }
            other => panic!("expected terminal, got {other:?}"),
        }
        assert!(
            waited < Duration::from_millis(500),
            "throttled wait must wake on completion, waited {waited:?}"
        );
    }

    #[tokio::test]
    async fn progress_ring_buffer_keeps_newest_20_redacted_lines() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let runtime = register(&manager, "ws", "s1", "sh_ring");
        for index in 0..30u64 {
            let stream = if index % 2 == 0 { "stdout" } else { "stderr" };
            runtime.record_progress(stream, index, &format!("line-{index}"));
        }
        let result = manager
            .poll_handle("ws", "s1", "sh_ring", 0)
            .await
            .expect("poll running ring");
        let tail = match result {
            ShellPollResult::Running { progress_tail, .. } => progress_tail,
            other => panic!("expected running, got {other:?}"),
        };
        assert_eq!(tail.len(), MAX_SHELL_PROGRESS_TAIL_LINES);
        assert_eq!(tail.first().map(|line| line.line.as_str()), Some("line-10"));
        assert_eq!(tail.last().map(|line| line.line.as_str()), Some("line-29"));
        assert_eq!(tail[0].stream, "stdout");
        assert_eq!(tail[1].stream, "stderr");
        assert_eq!(tail[1].elapsed_ms, 11);
    }

    #[tokio::test]
    async fn abandoned_guard_marks_lost_and_frees_quota_on_panic() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let runtime = register(&manager, "ws", "s1", "sh_panic");
        let guard = runtime.abandon_guard();
        let spawned = tokio::spawn(async move {
            let _guard = guard;
            let _runtime = runtime;
            tokio::task::yield_now().await;
            panic!("simulated managed shell task panic");
        });
        assert!(spawned.await.is_err(), "task must have panicked");
        // The Drop guard freed the quota slot.
        assert_eq!(manager.active_handle_count("ws", "s1"), 0);
        let mut extra = Vec::new();
        for _ in 0..MAX_ACTIVE_SHELL_HANDLES_PER_SESSION {
            extra.push(
                manager
                    .try_reserve_slot("ws", "s1")
                    .expect("quota restored after abandonment"),
            );
        }
        drop(extra);
        let error = manager
            .poll_handle("ws", "s1", "sh_panic", 0)
            .await
            .expect_err("abandoned handle is lost");
        assert!(
            error.to_string().contains("shell.async_handle_lost"),
            "unexpected error: {error:#}"
        );
        // The lost entry is removed after the poll observes it.
        let again = manager
            .poll_handle("ws", "s1", "sh_panic", 0)
            .await
            .expect_err("lost handle removed");
        assert!(again.to_string().contains("shell.handle_not_found"));
    }

    #[tokio::test]
    async fn abandoned_handle_is_never_listed_as_active() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let runtime = register(&manager, "ws", "s1", "sh_abandoned");
        let healthy = register(&manager, "ws", "s1", "sh_healthy");
        // Dropping the guard without completing abandons sh_abandoned.
        drop(runtime.abandon_guard());
        let listed = manager.list_session_handles("ws", "s1");
        assert_eq!(listed.len(), 1, "abandoned handle must be filtered: {listed:?}");
        assert_eq!(listed[0].handle_id, "sh_healthy");
        assert_eq!(listed[0].status, "running");
        assert!(!listed[0].completed);
        // Poll still surfaces the loss and removes the entry.
        let error = manager
            .poll_handle("ws", "s1", "sh_abandoned", 0)
            .await
            .expect_err("abandoned handle poll must fail as lost");
        assert!(error.to_string().contains("shell.async_handle_lost"));
        drop(healthy);
    }

    #[tokio::test]
    async fn poll_timeout_cancel_is_delayed_safety_net_beyond_native_deadline() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let reserve_with = |handle_id: &str, elapsed: Duration, timeout: Duration| {
            let reservation = manager
                .try_reserve_slot("ws", "s1")
                .expect("reserve slot");
            let mut run_spec = spec("ws", "s1", handle_id);
            run_spec.started_at = Instant::now() - elapsed;
            run_spec.timeout = Some(timeout);
            manager
                .register_handle(reservation, run_spec)
                .expect("register handle")
        };
        // Just past the plan timeout but inside the grace window: the native
        // wall clock owns `timed_out` classification, so poll must not cancel.
        let within_grace = reserve_with(
            "sh_within_grace",
            Duration::from_millis(500),
            Duration::from_millis(400),
        );
        let polled = manager
            .poll_handle("ws", "s1", "sh_within_grace", 0)
            .await
            .expect("poll within grace");
        assert!(matches!(polled, ShellPollResult::Running { .. }));
        assert!(
            !within_grace.cancel_token().is_cancelled(),
            "poll must leave timeout classification to the native wall clock"
        );
        // Well past timeout + grace: the safety net finally cancels.
        let past_grace = reserve_with(
            "sh_past_grace",
            POLL_TIMEOUT_CANCEL_GRACE + Duration::from_secs(2),
            Duration::from_secs(1),
        );
        let polled = manager
            .poll_handle("ws", "s1", "sh_past_grace", 0)
            .await
            .expect("poll past grace");
        assert!(matches!(polled, ShellPollResult::Running { .. }));
        assert!(
            past_grace.cancel_token().is_cancelled(),
            "delayed safety net must still cancel a hung handle"
        );
    }

    #[tokio::test]
    async fn drain_purges_pending_wakeup_notice_and_suppresses_late_enqueue() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let runtime = register(&manager, "ws", "s1", "sh_drained_notice");
        let drained_notice = |index: usize| {
            let mut notice = notice(index);
            notice.handle_id = "sh_drained_notice".to_owned();
            notice
        };
        // A notice enqueued before the drain lands in the session FIFO.
        assert!(manager.enqueue_pending_wakeup_for_handle(
            "ws",
            "s1",
            "sh_drained_notice",
            drained_notice(1)
        ));
        assert_eq!(manager.pending_wakeup_count("ws", "s1"), 1);
        let task_runtime = runtime.clone();
        let spawned = tokio::spawn(async move {
            task_runtime.cancel_token().cancelled().await;
            task_runtime.complete(interrupted_terminal());
        });
        let drained = manager
            .drain_session_handles("ws", "s1")
            .await
            .expect("drain session");
        spawned.await.expect("interrupt task joins");
        assert_eq!(drained, 1);
        assert_eq!(
            manager.pending_wakeup_count("ws", "s1"),
            0,
            "drain must purge pending notices of drained handles"
        );
        // A late enqueue after the drain is rejected atomically.
        assert!(!manager.enqueue_pending_wakeup_for_handle(
            "ws",
            "s1",
            "sh_drained_notice",
            drained_notice(2)
        ));
        assert!(!manager.enqueue_pending_wakeup_for_handle("ws", "s1", "sh_missing", notice(3)));
        assert_eq!(manager.pending_wakeup_count("ws", "s1"), 0);
    }

    #[tokio::test]
    async fn pending_shell_wakeup_queue_evicts_oldest_over_16_and_renders_untrusted_context() {
        let manager = ShellAsyncRunManager::new();
        for index in 0..20 {
            manager.enqueue_pending_wakeup("ws", "s1", notice(index));
        }
        assert_eq!(
            manager.pending_wakeup_count("ws", "s1"),
            MAX_PENDING_SHELL_WAKEUPS_PER_SESSION
        );
        assert_eq!(manager.dropped_wakeup_count("ws", "s1"), 4);
        let drained = manager.drain_pending_wakeups("ws", "s1");
        assert_eq!(drained.len(), MAX_PENDING_SHELL_WAKEUPS_PER_SESSION);
        assert_eq!(drained.first().map(|n| n.handle_id.as_str()), Some("sh_4"));
        assert_eq!(drained.last().map(|n| n.handle_id.as_str()), Some("sh_19"));
        assert_eq!(manager.pending_wakeup_count("ws", "s1"), 0);
        assert_eq!(
            manager.dropped_wakeup_count("ws", "s1"),
            0,
            "draining wakeups must clear the dropped counter"
        );
        assert!(manager.drain_pending_wakeups("ws", "s1").is_empty());

        let rendered = render_shell_wakeup_notices_context(&drained).expect("rendered block");
        assert!(rendered.contains("\"content_trust\":\"untrusted_external_tool_output\""));
        let parsed: serde_json::Value = serde_json::from_str(&rendered).expect("valid json");
        assert_eq!(parsed["content_trust"], "untrusted_external_tool_output");
        assert_eq!(
            parsed["wakeup_notices"].as_array().map(Vec::len),
            Some(MAX_PENDING_SHELL_WAKEUPS_PER_SESSION)
        );
        assert!(render_shell_wakeup_notices_context(&[]).is_none());
    }

    #[tokio::test]
    async fn drain_session_handles_and_shutdown_cancel_only_matching_or_all_live_tokens() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let mut runtimes = Vec::new();
        for (session, handle_id) in [("s1", "sh_1a"), ("s1", "sh_1b"), ("s2", "sh_2a")] {
            let runtime = register(&manager, "ws", session, handle_id);
            let task_runtime = runtime.clone();
            let spawned = tokio::spawn(async move {
                task_runtime.cancel_token().cancelled().await;
                task_runtime.complete(interrupted_terminal());
            });
            // Dropping the JoinHandle detaches the task; it lives until cancelled.
            drop(spawned);
            runtimes.push(runtime);
        }
        let s1_tokens = [
            runtimes[0].cancel_token(),
            runtimes[1].cancel_token(),
        ];
        let s2_token = runtimes[2].cancel_token();

        let drained = manager
            .drain_session_handles("ws", "s1")
            .await
            .expect("drain s1");
        assert_eq!(drained, 2);
        assert!(s1_tokens[0].is_cancelled());
        assert!(s1_tokens[1].is_cancelled());
        assert!(!s2_token.is_cancelled(), "drain must not touch s2");
        let remaining = manager.list_session_handles("ws", "s1");
        assert!(remaining.is_empty(), "s1 entries removed: {remaining:?}");
        let s2_running = manager
            .poll_handle("ws", "s2", "sh_2a", 0)
            .await
            .expect("s2 still live");
        assert!(matches!(s2_running, ShellPollResult::Running { .. }));

        manager.shutdown().await.expect("shutdown");
        assert!(s2_token.is_cancelled(), "shutdown cancels every live token");
        assert!(manager.list_session_handles("ws", "s2").is_empty());
        assert_eq!(manager.active_handle_count("ws", "s2"), 0);
    }

    #[tokio::test]
    async fn poll_batch_dedupes_handle_ids_and_reports_lost_row_without_failing_batch() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let lost_runtime = register(&manager, "ws", "s1", "sh_lost");
        let _ok_runtime = register(&manager, "ws", "s1", "sh_ok");
        // Dropping the guard without completing abandons only sh_lost.
        drop(lost_runtime.abandon_guard());
        let snapshot = manager
            .poll_batch(
                "ws",
                "s1",
                &[
                    "sh_lost".to_owned(),
                    "sh_ok".to_owned(),
                    "sh_ok".to_owned(),
                    "sh_lost".to_owned(),
                ],
                0,
            )
            .await
            .expect("batch with one lost handle still returns healthy rows");
        let lost_ids: Vec<&str> = snapshot.lost.iter().map(|row| row.handle_id.as_str()).collect();
        assert_eq!(lost_ids, vec!["sh_lost"]);
        let running_ids: Vec<&str> = snapshot
            .running
            .iter()
            .map(|row| row.handle_id.as_str())
            .collect();
        assert_eq!(running_ids, vec!["sh_ok"], "duplicates must be collapsed");
        assert!(snapshot.completed.is_empty());
        // The lost entry was removed, the healthy handle is still pollable.
        assert!(manager
            .poll_handle("ws", "s1", "sh_lost", 0)
            .await
            .expect_err("lost handle removed")
            .to_string()
            .contains("shell.handle_not_found"));
        let _ = manager
            .poll_handle("ws", "s1", "sh_ok", 0)
            .await
            .expect("healthy handle survives");
    }

    #[tokio::test]
    async fn shutdown_rejects_late_reservation_and_registration() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let stale_reservation = manager.try_reserve_slot("ws", "s1").expect("reserve");
        manager.shutdown().await.expect("shutdown");
        let reserve_error = manager
            .try_reserve_slot("ws", "s1")
            .expect_err("reservation rejected after shutdown");
        assert!(reserve_error.to_string().contains("shell.async_shutdown"));
        let register_error = manager
            .register_handle(stale_reservation, spec("ws", "s1", "sh_late"))
            .err()
            .expect("registration rejected after shutdown");
        assert!(register_error.to_string().contains("shell.async_shutdown"));
        assert!(manager.list_session_handles("ws", "s1").is_empty());
    }

    #[tokio::test]
    async fn drain_epoch_prevents_late_promotion_after_session_drain() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let reservation = manager.try_reserve_slot("ws", "s1").expect("reserve");
        let drained = manager
            .drain_session_handles("ws", "s1")
            .await
            .expect("drain empty session");
        assert_eq!(drained, 0);
        let error = manager
            .register_handle(reservation, spec("ws", "s1", "sh_late"))
            .err()
            .expect("reservation from before drain cannot promote");
        assert!(error.to_string().contains("shell.async_drained"));
    }

    #[tokio::test]
    async fn drain_reports_handles_that_never_terminate_within_grace() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        // The runtime never completes or observes cancellation, so the bounded
        // drain grace expires and the handle must be reported as unterminated.
        let _runtime = register(&manager, "ws", "s1", "sh_stuck");
        let error = manager
            .drain_session_handles("ws", "s1")
            .await
            .expect_err("unterminated handle must fail the drain");
        assert!(
            error
                .to_string()
                .contains("shell.async_shutdown_unterminated"),
            "unexpected error: {error:#}"
        );
    }

    #[tokio::test]
    async fn completed_tombstones_are_capped_process_wide() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        for session in 0..10 {
            let session_id = format!("s{session}");
            for index in 0..MAX_COMPLETED_SHELL_HANDLES_PER_SESSION {
                let runtime = register(
                    &manager,
                    "ws",
                    &session_id,
                    &format!("sh_{session}_{index}"),
                );
                runtime.complete(completed_terminal(index as u64));
            }
        }
        let mut total = 0usize;
        for session in 0..10 {
            total += manager.completed_handle_count("ws", &format!("s{session}"));
        }
        assert_eq!(total, MAX_COMPLETED_SHELL_HANDLES_TOTAL);
    }

    #[tokio::test]
    async fn shutdown_and_drain_cancel_and_wait_for_unpromoted_reservation() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let reservation = manager.try_reserve_slot("ws", "s1").expect("reserve");
        let cancel = reservation.cancel_token();
        let guard = reservation.arm_completion_guard();
        let finished = Arc::new(AtomicBool::new(false));
        let finished_task = Arc::clone(&finished);
        tokio::spawn(async move {
            cancel.cancelled().await;
            tokio::time::sleep(Duration::from_millis(40)).await;
            finished_task.store(true, Ordering::SeqCst);
            drop(guard);
        });

        let other = manager.try_reserve_slot("ws", "s2").expect("reserve s2");
        let other_cancel = other.cancel_token();
        let drained = manager
            .drain_session_handles("ws", "s1")
            .await
            .expect("drain s1");
        assert_eq!(drained, 1);
        assert!(reservation.cancel_token().is_cancelled());
        assert!(
            finished.load(Ordering::SeqCst),
            "drain must wait for the spawned pre-promotion task to drop its guard"
        );
        assert!(
            !other_cancel.is_cancelled(),
            "drain_session_handles(ws, s1) must not affect s2"
        );
        drop(reservation);

        // Repeat with manager.shutdown().
        let other_guard = other.arm_completion_guard();
        let other_finished = Arc::new(AtomicBool::new(false));
        let other_finished_task = Arc::clone(&other_finished);
        tokio::spawn(async move {
            other_cancel.cancelled().await;
            tokio::time::sleep(Duration::from_millis(40)).await;
            other_finished_task.store(true, Ordering::SeqCst);
            drop(other_guard);
        });
        manager.shutdown().await.expect("shutdown");
        assert!(other.cancel_token().is_cancelled());
        assert!(
            other_finished.load(Ordering::SeqCst),
            "shutdown must wait for spawned pre-promotion reservations"
        );
    }

    #[tokio::test]
    async fn completed_tombstone_elapsed_ms_is_frozen_in_list_session_handles() {
        let manager = Arc::new(ShellAsyncRunManager::new());
        let runtime = register(&manager, "ws", "s1", "sh_frozen");
        runtime.complete(completed_terminal(42));
        tokio::time::sleep(Duration::from_millis(60)).await;
        let handles = manager.list_session_handles("ws", "s1");
        assert_eq!(handles.len(), 1);
        assert!(handles[0].completed);
        assert_eq!(
            handles[0].elapsed_ms, 42,
            "completed tombstone elapsed_ms must stay frozen at terminal.elapsed_ms"
        );
    }

    #[tokio::test]
    async fn drain_matching_ignores_abandoned_and_does_not_miscount_completed_after_first_times_out(
    ) {
        let manager = Arc::new(ShellAsyncRunManager::new());
        // Handle 1 stalls forever (never completes or observes cancel).
        let _stalled = register(&manager, "ws", "s1", "sh_1_stalled");
        // Handle 2 finishes immediately when cancelled.
        let fast = register(&manager, "ws", "s1", "sh_2_fast");
        let fast_task = fast.clone();
        tokio::spawn(async move {
            fast_task.cancel_token().cancelled().await;
            fast_task.complete(interrupted_terminal());
        });
        // Handle 3 is already abandoned before drain runs.
        let abandoned = register(&manager, "ws", "s1", "sh_3_abandoned");
        drop(abandoned.abandon_guard());
        drop(abandoned);

        let error = manager
            .drain_matching_with_grace(
                |ws, sess| ws == "ws" && sess == "s1",
                Duration::from_millis(50),
            )
            .await
            .expect_err("stalled handle must still report unterminated");
        assert_eq!(
            error.to_string(),
            "shell.async_shutdown_unterminated: handles=1",
            "only the stalled handle should count as unterminated: {error:#}"
        );
    }
}
