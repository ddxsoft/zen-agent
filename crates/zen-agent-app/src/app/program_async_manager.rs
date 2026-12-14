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
//!   caller observing the same handle id gets `program.handle_not_found`;
//! * at most [`MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION`] live handles per session,
//!   enforced under the pool lock so concurrent promotions cannot race the last
//!   slot;
//! * a run finishing inside the wait window never registers a handle and is
//!   never promoted to `RUNNING`;
//! * the write-lock guard and observer guard are moved into the spawned task and
//!   released only after the future (which closes the ledger row) returned;
//! * the execution observes the handle token only: ending the calling turn must
//!   never interrupt a background handle.

use std::{
    collections::VecDeque,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

use anyhow::{anyhow, Result};
use tokio::sync::{watch, Mutex};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zen_agent_domain::ProgramSubcommandClass;
use zen_agent_ports::{MarkProgramRunRunning, ProgramRunStorePort};

use crate::app::program_run_recovery::ProgramWriteLockGuard;

/// A single session may keep at most this many live background handles.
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
/// Grace period granted to a cancelled background run before `cancel` returns.
const CANCEL_GRACE: Duration = Duration::from_secs(5);

/// Everything the manager needs to promote one admitted run to a background
/// handle. Owned so the spawned task is `'static`.
pub(crate) struct ProgramAsyncRunSpec {
    pub workspace_id: String,
    pub session_id: String,
    pub program_id: String,
    pub run_id: String,
    #[allow(dead_code)]
    pub subcommand: String,
    #[allow(dead_code)]
    pub classification: ProgramSubcommandClass,
    #[allow(dead_code)]
    pub intent_id: String,
    pub timeout: Duration,
    pub store: Option<Arc<dyn ProgramRunStorePort>>,
    /// Write scope held by the background execution until it closes the ledger.
    pub write_lock: Option<ProgramWriteLockGuard>,
    /// Progress/interrupt observer registration owned by the background task.
    pub observer: Option<zen_agent_adapters::ProgramExecutionObserverGuard>,
    /// Newest redacted progress lines, written by the continuation's forwarder.
    pub progress: Arc<StdMutex<VecDeque<String>>>,
}

/// Result of one `submit_or_promote` call.
pub(crate) enum AsyncProgramSubmitOutcome {
    /// The run finished inside the wait window; no handle was registered.
    Finished(String),
    /// The run outlived the wait window and is now a live background handle.
    Running { handle_id: String, run_id: String },
}

/// Result of one `poll_handle` call.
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

/// Idempotency outcome of one `cancel_handle` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AsyncProgramCancelOutcome {
    Interrupted,
    AlreadyFinished,
}

/// Terminal result published by the background task, taken exactly once.
#[derive(Default)]
struct HandleCompletion {
    slot: StdMutex<Option<Result<String>>>,
}

impl HandleCompletion {
    fn complete(&self, result: Result<String>) {
        *self
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(result);
    }

    fn take(&self) -> Option<Result<String>> {
        self.slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    fn is_complete(&self) -> bool {
        self.slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }
}

/// One live background handle.
struct HandleEntry {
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
    /// Kept so cancellation can wait for the task and so an already finished
    /// handle never leaves a detached task behind.
    join: tokio::task::JoinHandle<()>,
}

/// Process-wide pool of managed asynchronous program handles.
pub(crate) struct ProgramAsyncRunManager {
    handles: Mutex<std::collections::HashMap<String, HandleEntry>>,
}

impl Default for ProgramAsyncRunManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ProgramAsyncRunManager {
    pub(crate) fn new() -> Self {
        Self {
            handles: Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// Spawns the background execution and either returns its terminal result
    /// (finished inside `wait_secs`) or promotes it to a durable `RUNNING`
    /// handle.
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
        let ProgramAsyncRunSpec {
            workspace_id,
            session_id,
            program_id,
            run_id,
            subcommand: _,
            classification: _,
            intent_id: _,
            timeout,
            store,
            write_lock,
            observer,
            progress,
        } = spec;

        let handle_id = format!("handle_{}", Uuid::new_v4().simple());
        let token = CancellationToken::new();
        let completion = Arc::new(HandleCompletion::default());
        let (done_tx, done_rx) = watch::channel(false);
        let future = make_future(token.clone());

        let task_completion = completion.clone();
        let task_done_tx = done_tx.clone();
        let join = tokio::spawn(async move {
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
            return match completion.take() {
                Some(Ok(result_json)) => Ok(AsyncProgramSubmitOutcome::Finished(result_json)),
                Some(Err(error)) => Err(error),
                None => Err(anyhow!("program.async_handle_finished_without_result")),
            };
        }

        // Promotion is serialized with the pool lock: the session limit and the
        // `STARTED -> RUNNING` write must be decided against one consistent view.
        let mut handles = self.handles.lock().await;
        let active = handles
            .values()
            .filter(|entry| {
                entry.workspace_id == workspace_id && entry.session_id == session_id
            })
            .count();
        if active >= MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION {
            drop(handles);
            token.cancel();
            let _ = tokio::time::timeout(CANCEL_GRACE, join).await;
            return Err(anyhow!("program.async_limit_exceeded"));
        }
        if let Some(store) = store.as_ref() {
            let promotion = store
                .mark_running(MarkProgramRunRunning {
                    run_id: run_id.clone(),
                    handle_id: handle_id.clone(),
                })
                .await;
            let promoted = matches!(promotion, Ok(true));
            if !promoted {
                // The run may have finished in the gap between the wait timeout
                // and the promotion; prefer the real terminal result to a
                // spurious promotion failure.
                if let Some(result) = completion.take() {
                    drop(handles);
                    return match result {
                        Ok(result_json) => Ok(AsyncProgramSubmitOutcome::Finished(result_json)),
                        Err(error) => Err(error),
                    };
                }
                drop(handles);
                token.cancel();
                let _ = tokio::time::timeout(CANCEL_GRACE, join).await;
                return Err(anyhow!(
                    "program.async_promotion_failed: run {run_id} could not be promoted to RUNNING"
                ));
            }
        }
        handles.insert(
            handle_id.clone(),
            HandleEntry {
                workspace_id,
                session_id,
                program_id,
                run_id: run_id.clone(),
                started_at: Instant::now(),
                timeout,
                cancel: token,
                done_tx,
                completion,
                progress,
                last_zero_poll_at: None,
                join,
            },
        );
        drop(handles);
        Ok(AsyncProgramSubmitOutcome::Running { handle_id, run_id })
    }

    /// Waits up to `wait_secs` (clamped to [`MAX_POLL_WAIT_SECS`]) for the
    /// handle to finish, returning the newest progress tail otherwise.
    pub(crate) async fn poll_handle(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_id: &str,
        wait_secs: u64,
    ) -> Result<AsyncProgramPollResult> {
        let wait_secs = wait_secs.min(MAX_POLL_WAIT_SECS);
        let mut throttle = None;
        let (completion, mut done_rx, progress, run_id);
        {
            let mut handles = self.handles.lock().await;
            let entry = handles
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
        }
        if let Some(delay) = throttle {
            tokio::time::sleep(delay).await;
        }

        let deadline = Instant::now() + Duration::from_secs(wait_secs);
        loop {
            if completion.is_complete() {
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

        let mut handles = self.handles.lock().await;
        let Some(entry) = handles.get(handle_id) else {
            return Err(anyhow!("program.handle_not_found"));
        };
        if entry.workspace_id != workspace_id || entry.session_id != session_id {
            return Err(anyhow!("program.handle_not_found"));
        }
        // Snapshot every field the running answer needs before the completion
        // branch may take the handle out of the pool.
        let finished = entry.completion.take();
        let elapsed = entry.started_at.elapsed();
        let elapsed_ms = elapsed.as_millis().min(u64::MAX as u128) as u64;
        // The sandbox enforces the wall clock itself; cancelling here only makes
        // a wedged child observable as interrupted a little earlier.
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
        if let Some(result) = finished {
            handles.remove(handle_id);
            return match result {
                Ok(result_json) => Ok(AsyncProgramPollResult::Finished { result_json }),
                Err(error) => Err(error),
            };
        }
        Ok(AsyncProgramPollResult::Running {
            handle_id: handle_id.to_owned(),
            run_id,
            elapsed_ms,
            progress_tail,
            throttled: throttle.is_some(),
        })
    }

    /// Cancels one owned handle and waits (bounded) for its graceful interrupt
    /// to close the run. Repeating the call is idempotent.
    ///
    /// A handle id that exists but belongs to another `(workspace, session)` is
    /// rejected with `program.handle_not_found`; a handle that is already gone
    /// reports [`AsyncProgramCancelOutcome::AlreadyFinished`].
    pub(crate) async fn cancel_handle(
        &self,
        workspace_id: &str,
        session_id: &str,
        handle_id: &str,
    ) -> Result<AsyncProgramCancelOutcome> {
        let entry = {
            let mut handles = self.handles.lock().await;
            let Some(entry) = handles.get(handle_id) else {
                return Ok(AsyncProgramCancelOutcome::AlreadyFinished);
            };
            if entry.workspace_id != workspace_id || entry.session_id != session_id {
                return Err(anyhow!("program.handle_not_found"));
            }
            if entry.completion.is_complete() {
                if let Some(entry) = handles.remove(handle_id) {
                    entry.join.abort();
                }
                return Ok(AsyncProgramCancelOutcome::AlreadyFinished);
            }
            handles
                .remove(handle_id)
                .expect("handle existence checked under the pool lock")
        };
        entry.cancel.cancel();
        let mut done_rx = entry.done_tx.subscribe();
        let _ = tokio::time::timeout(CANCEL_GRACE, wait_until_done(&mut done_rx)).await;
        Ok(AsyncProgramCancelOutcome::Interrupted)
    }

    /// Cancels and waits for every live handle owned by one session; returns the
    /// number of handles that were active.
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

    /// Cancels and waits for every live handle in the process.
    #[allow(dead_code)]
    pub(crate) async fn shutdown_all(&self) -> Result<()> {
        self.drain_matching(|_| true).await?;
        Ok(())
    }

    async fn drain_matching<F>(&self, matches: F) -> Result<usize>
    where
        F: Fn(&HandleEntry) -> bool,
    {
        let drained: Vec<HandleEntry> = {
            let mut handles = self.handles.lock().await;
            let selected: Vec<String> = handles
                .iter()
                .filter(|(_, entry)| matches(entry))
                .map(|(handle_id, _)| handle_id.clone())
                .collect();
            selected
                .into_iter()
                .filter_map(|handle_id| handles.remove(&handle_id))
                .collect()
        };
        if drained.is_empty() {
            return Ok(0);
        }
        let count = drained.len();
        let deadline = Instant::now() + CANCEL_GRACE;
        let mut receivers = Vec::with_capacity(count);
        for entry in &drained {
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

    #[cfg(test)]
    pub(crate) async fn active_handle_count(&self, workspace_id: &str, session_id: &str) -> usize {
        self.handles
            .lock()
            .await
            .values()
            .filter(|entry| {
                entry.workspace_id == workspace_id && entry.session_id == session_id
            })
            .count()
    }
}

/// Resolves once the completion flag flips. Returns `false` when the background
/// task disappeared without publishing a completion (panic/abort).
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
            atomic::{AtomicBool, Ordering},
            Arc, Mutex,
        },
        time::{Duration, Instant},
    };

    use anyhow::Result;
    use async_trait::async_trait;
    use zen_agent_domain::{
        ProgramRunRecord, ProgramRunState, ProgramSubcommandClass, SecurityDigest,
    };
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
    /// pool, promotion ordering, throttle) is exercised for real; this only
    /// replaces the SQLite row so the assertions can observe promotion order.
    #[derive(Default)]
    struct RecordingStore {
        inner: Mutex<RecordingStoreState>,
    }

    #[derive(Default)]
    struct RecordingStoreState {
        runs: HashMap<String, ProgramRunRecord>,
        mark_running_calls: usize,
        mark_finished_calls: usize,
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

        fn handle_of(&self, run_id: &str) -> Option<String> {
            self.inner
                .lock()
                .expect("store lock")
                .runs
                .get(run_id)
                .and_then(|run| run.handle_id.clone())
        }

        async fn seed(&self, record: ProgramRunRecord) {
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
            subcommand: "shot generate".to_owned(),
            classification: ProgramSubcommandClass::Write,
            intent_id: "intent_async".to_owned(),
            timeout: Duration::from_secs(30),
            store,
            write_lock: None,
            observer: None,
            progress: Arc::new(Mutex::new(VecDeque::new())),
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

    fn poll_running(result: &AsyncProgramPollResult) -> (&str, &str, bool) {
        match result {
            AsyncProgramPollResult::Running {
                handle_id,
                run_id,
                throttled,
                ..
            } => (handle_id, run_id, *throttled),
            AsyncProgramPollResult::Finished { result_json } => {
                panic!("expected a running poll, got finished: {result_json}")
            }
        }
    }

    #[tokio::test]
    async fn fast_completion_within_wait_secs_returns_finished_without_handle() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        let store = Arc::new(RecordingStore::default());
        store.seed(run_record("run_fast")).await;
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
            manager.active_handle_count("ws-async", "session-async").await,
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
        store.seed(run_record("run_slow")).await;
        let table = ProgramWriteLockTable::default();
        let guard = table.try_acquire("ws-async", "session-async", "anim")?;
        let mut spec = spec_with(
            "run_slow",
            Some(store.clone() as Arc<dyn ProgramRunStorePort>),
        );
        spec.write_lock = Some(guard);

        let started = Instant::now();
        // The wait window is expressed in whole seconds, so a 400 ms run is
        // promoted immediately (wait 0) and must still leave the submit early.
        let outcome = manager
            .submit_or_promote(spec, 0, |_token| {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    Ok(SUCCEEDED_JSON.to_owned())
                })
            })
            .await?;
        let (handle_id, run_id) = running_handle(&outcome);
        let handle_id = handle_id.to_owned();
        let run_id = run_id.to_owned();
        assert_eq!(run_id, "run_slow");
        assert!(
            started.elapsed() < Duration::from_millis(400),
            "the submit must return as soon as the wait window expires"
        );
        assert_eq!(
            manager.active_handle_count("ws-async", "session-async").await,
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
            .poll_handle("ws-async", "session-async", &handle_id, 5)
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
        assert_eq!(manager.active_handle_count("ws-async", "session-async").await, 0);
        assert_eq!(
            store.state_of("run_slow"),
            Some(ProgramRunState::Running),
            "the manager must not close the ledger row; only the background future does"
        );
        assert_eq!(
            store.mark_finished_calls(),
            0,
            "the manager itself never closes the ledger row"
        );
        Ok(())
    }

    #[tokio::test]
    async fn rejects_fifth_concurrent_handle_with_program_async_limit_exceeded() -> Result<()> {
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
            manager.active_handle_count("ws-async", "session-async").await,
            MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION
        );

        let error = manager
            .submit_or_promote(spec("run_limit_5"), 0, |token| {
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
            manager
                .drain_session_handles("ws-async", "session-async")
                .await?,
            MAX_ACTIVE_ASYNC_HANDLES_PER_SESSION
        );
        assert_eq!(manager.active_handle_count("ws-async", "session-async").await, 0);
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
        let (_, _, throttled) = poll_running(&first);
        assert!(!throttled, "the first zero-wait poll is not throttled");
        match first {
            AsyncProgramPollResult::Running { progress_tail, .. } => {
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
            _ => unreachable!("checked above"),
        }

        let second_started = Instant::now();
        let second = manager
            .poll_handle("ws-async", "session-async", &handle_id, 0)
            .await?;
        let elapsed = second_started.elapsed();
        let (_, _, throttled) = poll_running(&second);
        assert!(
            throttled,
            "a back-to-back zero-wait poll must report throttled=true"
        );
        assert!(
            elapsed >= Duration::from_millis(900),
            "a back-to-back zero-wait poll must wait out the {MIN_POLL_ZERO_INTERVAL_MS}ms window, got {elapsed:?}"
        );

        assert_eq!(
            manager
                .drain_session_handles("ws-async", "session-async")
                .await?,
            1
        );
        Ok(())
    }

    #[tokio::test]
    async fn cancel_triggers_graceful_interrupt_and_drain_session_closes_active_handles() -> Result<()>
    {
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
        assert_eq!(manager.active_handle_count("ws-async", "session-async").await, 0);
        assert_eq!(
            manager
                .cancel_handle("ws-async", "session-async", &handle_id)
                .await?,
            AsyncProgramCancelOutcome::AlreadyFinished,
            "cancelling an already closed handle is idempotent"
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
            2
        );
        assert_eq!(manager.active_handle_count("ws-async", "session-async").await, 0);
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
    async fn failed_promotion_cancels_the_background_run_and_fails_closed() -> Result<()> {
        let manager = ProgramAsyncRunManager::new();
        // No seeded STARTED row => `mark_running` returns false.
        let store = Arc::new(RecordingStore::default());
        let spec = spec_with(
            "run_missing",
            Some(store.clone() as Arc<dyn ProgramRunStorePort>),
        );
        let cancelled = Arc::new(AtomicBool::new(false));
        let observed = cancelled.clone();

        let error = manager
            .submit_or_promote(spec, 0, move |token| {
                Box::pin(async move {
                    token.cancelled().await;
                    observed.store(true, Ordering::SeqCst);
                    Ok(INTERRUPTED_JSON.to_owned())
                })
            })
            .await
            .err()
            .expect("a failed RUNNING promotion must fail closed");
        assert!(
            error.to_string().contains("program.async_promotion_failed"),
            "promotion failure reason: {error}"
        );
        assert!(
            cancelled.load(Ordering::SeqCst),
            "a failed promotion must cancel the already spawned background run"
        );
        assert_eq!(manager.active_handle_count("ws-async", "session-async").await, 0);
        assert_eq!(store.mark_running_calls(), 1);
        Ok(())
    }
}
