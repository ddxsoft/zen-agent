//! Session-scoped managed-program write serialization, duplicate-write guards,
//! and the crash-recovery admission guard.
//!
//! Three mechanisms bound a session's managed dispatch:
//!
//! * [`ProgramWriteLockTable`] serializes writes per `(workspace, session,
//!   program)` with an RAII [`ProgramWriteLockGuard`] released on drop. The
//!   admission pre-check rejects a concurrent write; the dispatch path acquires
//!   the guard for the whole execution so the check cannot be raced.
//! * [`enforce_write_repeat_reason`] consults the durable `program_runs_v1`
//!   ledger and demands an explicit non-blank, bounded `repeat_reason` for a
//!   duplicate successful write argv. `read` classification never consults the
//!   ledger.
//! * [`evaluate_recovery_guard`] implements the fail-closed crash-recovery
//!   matrix: an unresolved `outcome_unknown` prior blocks new non-recovery
//!   writes (`program.reconcile_required`), mutating recovery subcommands must
//!   repeat the prior `intent_id` (`program.intent_required`), and a genuine
//!   recovery run receives a server-bound `recovery_of` prior `run_id`.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard},
};

use anyhow::{ensure, Result};
use zen_agent_domain::{
    ProgramRegistration, ProgramRunRecord, ProgramSubcommandClass, SecurityDigest,
    MAX_REPEAT_REASON_BYTES,
};
use zen_agent_ports::ProgramRunStorePort;

/// One serialized write scope: `(workspace_id, session_id, program_id)`.
type ProgramWriteLockScopeKey = (String, String, String);

/// Global exclusive resource key used by `write_lock_scope = "program"` and by
/// fail-closed `arg_key` extraction fallbacks.
pub(crate) const GLOBAL_WRITE_LOCK_KEY: &str = "*";

/// In-process registry of managed-program writes currently in flight.
///
/// The table is shared by cloning the `Arc` it wraps. Each scope stores the set
/// of currently held resource keys: `"*"` is the global exclusive lock, any
/// other key names one resource under `write_lock_scope = "arg_key"`.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProgramWriteLockTable {
    held: Arc<Mutex<HashMap<ProgramWriteLockScopeKey, HashSet<String>>>>,
}

impl ProgramWriteLockTable {
    /// Acquires the global exclusive write scope, or fails with
    /// `program.write_in_flight`.
    ///
    /// The returned guard releases the scope when dropped, including on every
    /// early-return error path in the caller.
    pub(crate) fn try_acquire(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
    ) -> Result<ProgramWriteLockGuard> {
        self.try_acquire_scoped(
            workspace_id,
            session_id,
            program_id,
            GLOBAL_WRITE_LOCK_KEY,
            1,
        )
    }

    /// Acquires one resource-scoped write lock, or fails with
    /// `program.write_in_flight`.
    ///
    /// * `resource_key == "*"` requires the scope to hold no lock at all;
    /// * any other key requires no global `"*"` lock, no existing lock on the
    ///   same key, and fewer than `max_concurrent` held locks.
    pub(crate) fn try_acquire_scoped(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
        resource_key: &str,
        max_concurrent: usize,
    ) -> Result<ProgramWriteLockGuard> {
        let scope_key = (
            workspace_id.to_owned(),
            session_id.to_owned(),
            program_id.to_owned(),
        );
        let mut held = self.lock_held();
        let resources = held.entry(scope_key.clone()).or_default();
        ensure!(
            !write_lock_scope_conflicts(resources, resource_key, max_concurrent),
            "program.write_in_flight"
        );
        resources.insert(resource_key.to_owned());
        Ok(ProgramWriteLockGuard {
            table: self.clone(),
            scope_key: Some(scope_key),
            resource_key: Some(resource_key.to_owned()),
        })
    }

    /// Read-only admission pre-check mirroring [`Self::try_acquire_scoped`].
    pub(crate) fn ensure_scoped_available(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
        resource_key: &str,
        max_concurrent: usize,
    ) -> Result<()> {
        let held = self.lock_held();
        let scope_key = (
            workspace_id.to_owned(),
            session_id.to_owned(),
            program_id.to_owned(),
        );
        if let Some(resources) = held.get(&scope_key) {
            ensure!(
                !write_lock_scope_conflicts(resources, resource_key, max_concurrent),
                "program.write_in_flight"
            );
        }
        Ok(())
    }

    /// Reports whether any write lock is currently held for the exact scope.
    pub(crate) fn is_write_in_flight(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
    ) -> bool {
        let held = self.lock_held();
        held.get(&(
            workspace_id.to_owned(),
            session_id.to_owned(),
            program_id.to_owned(),
        ))
        .is_some_and(|resources| !resources.is_empty())
    }

    fn lock_held(
        &self,
    ) -> MutexGuard<'_, HashMap<ProgramWriteLockScopeKey, HashSet<String>>> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn release(&self, scope_key: &ProgramWriteLockScopeKey, resource_key: &str) {
        let mut held = self.lock_held();
        if let Some(resources) = held.get_mut(scope_key) {
            resources.remove(resource_key);
            if resources.is_empty() {
                held.remove(scope_key);
            }
        }
    }
}

fn write_lock_scope_conflicts(
    held: &HashSet<String>,
    resource_key: &str,
    max_concurrent: usize,
) -> bool {
    if resource_key == GLOBAL_WRITE_LOCK_KEY {
        return !held.is_empty();
    }
    held.contains(GLOBAL_WRITE_LOCK_KEY)
        || held.contains(resource_key)
        || held.len() >= max_concurrent.max(1)
}

/// RAII guard returned by [`ProgramWriteLockTable::try_acquire_scoped`].
#[must_use = "dropping the guard immediately releases the write scope"]
#[derive(Debug)]
pub(crate) struct ProgramWriteLockGuard {
    table: ProgramWriteLockTable,
    scope_key: Option<ProgramWriteLockScopeKey>,
    resource_key: Option<String>,
}

impl Drop for ProgramWriteLockGuard {
    fn drop(&mut self) {
        if let (Some(scope_key), Some(resource_key)) =
            (self.scope_key.take(), self.resource_key.take())
        {
            self.table.release(&scope_key, &resource_key);
        }
    }
}

/// Scope of one candidate managed-program invocation in the durable ledger.
///
/// `argv_digest` is the **model argv digest** (before any server-injected
/// `--idempotency-key`), so repeat detection stays stable when only the
/// server-side key changes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProgramWriteScope<'a> {
    pub workspace_id: &'a str,
    pub session_id: &'a str,
    pub program_id: &'a str,
    pub argv_digest: &'a SecurityDigest,
}

/// Allows a duplicate `write` only when the caller explains why it is repeated.
///
/// `read` classification is never blocked: identical polling is normal and must
/// stay unbounded. The reason is operator-facing prose, so it is bounded in
/// BYTES (matching the tool input schema), never in characters. This pure
/// predicate backs both the store-backed enforcement and the unit tests.
pub(crate) fn check_write_repeat_reason(
    classification: ProgramSubcommandClass,
    prior_write_succeeded: bool,
    repeat_reason: Option<&str>,
) -> Result<()> {
    if classification != ProgramSubcommandClass::Write || !prior_write_succeeded {
        return Ok(());
    }
    let reason = repeat_reason.filter(|reason| !reason.trim().is_empty());
    ensure!(reason.is_some(), "program.repeat_reason_required");
    ensure!(
        reason.is_some_and(|reason| reason.len() <= MAX_REPEAT_REASON_BYTES),
        "program.repeat_reason_invalid"
    );
    Ok(())
}

/// Enforces [`check_write_repeat_reason`] against the durable run ledger.
///
/// The ledger is consulted only for `write`: `read` returns before any query so
/// repeated identical polls can never be mistaken for duplicate writes.
pub(crate) async fn enforce_write_repeat_reason(
    store: &dyn ProgramRunStorePort,
    scope: ProgramWriteScope<'_>,
    classification: ProgramSubcommandClass,
    repeat_reason: Option<&str>,
) -> Result<()> {
    if classification != ProgramSubcommandClass::Write {
        return Ok(());
    }
    let prior_write_succeeded = store
        .has_succeeded_write_for_argv(
            scope.workspace_id,
            scope.session_id,
            scope.program_id,
            scope.argv_digest.as_str(),
        )
        .await?;
    check_write_repeat_reason(classification, prior_write_succeeded, repeat_reason)
}

/// Admission decision for one managed invocation with respect to the durable
/// run ledger's unresolved prior runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RecoveryGuardOutcome {
    /// No unresolved prior run, or a `read` that may keep polling while one
    /// exists. `prior_unknown` carries the unresolved run for the approval card.
    Allowed {
        prior_unknown: Option<ProgramRunRecord>,
    },
    /// A genuine recovery invocation. `recovery_of` is bound to the prior run
    /// **server-side**; it is never accepted from the model.
    Recovery {
        prior: ProgramRunRecord,
        recovery_of: String,
        resolved_intent_id: String,
    },
    /// A non-recovery `write` while an unresolved prior run exists.
    Blocked {
        prior: ProgramRunRecord,
        next_read: Option<String>,
    },
    /// A mutating recovery subcommand without the prior run's `intent_id`.
    IntentRequired {
        prior: ProgramRunRecord,
        next_read: Option<String>,
    },
}

impl RecoveryGuardOutcome {
    /// Returns the unresolved prior run this decision is about, if any.
    pub(crate) fn prior_unknown(&self) -> Option<&ProgramRunRecord> {
        match self {
            Self::Allowed { prior_unknown } => prior_unknown.as_ref(),
            Self::Recovery { prior, .. }
            | Self::Blocked { prior, .. }
            | Self::IntentRequired { prior, .. } => Some(prior),
        }
    }

    /// Returns the server-bound prior `run_id` for a recovery decision.
    pub(crate) fn recovery_of(&self) -> Option<&str> {
        match self {
            Self::Recovery { recovery_of, .. } => Some(recovery_of),
            _ => None,
        }
    }
}

/// Evaluates the crash-recovery admission matrix against the durable ledger.
///
/// The rules are intentionally fail-closed:
///
/// * an unresolved prior run (finished `outcome_unknown`, or a write that ended
///   `interrupted`/`local_timeout`) blocks every non-recovery `write` with
///   [`RecoveryGuardOutcome::Blocked`];
/// * mutating recovery subcommands must repeat the prior `intent_id` verbatim,
///   otherwise they are [`RecoveryGuardOutcome::IntentRequired`];
/// * a `read` — including the configured reconcile subcommand and read-only
///   recovery subcommands — is never blocked, but the reconcile/read recovery
///   path binds `recovery_of` to the prior run server-side and still carries the
///   prior context so the approval card can highlight it.
///
/// `supplied_intent_id` must be the *raw* model-supplied intent, not the
/// server-generated fallback: a recovery write that omitted it can never prove
/// it is reconciling the same intent.
pub(crate) async fn evaluate_recovery_guard(
    store: &dyn ProgramRunStorePort,
    registration: &ProgramRegistration,
    workspace_id: &str,
    session_id: &str,
    subcommand: &str,
    classification: ProgramSubcommandClass,
    supplied_intent_id: Option<&str>,
) -> Result<RecoveryGuardOutcome> {
    let Some(prior) = store
        .find_unresolved_unknown_run(workspace_id, session_id, &registration.id)
        .await?
    else {
        return Ok(RecoveryGuardOutcome::Allowed {
            prior_unknown: None,
        });
    };
    let is_reconcile = registration.reconcile_subcommand.as_deref() == Some(subcommand);
    let is_recovery = is_reconcile
        || registration
            .recovery_subcommands
            .iter()
            .any(|recovery| recovery == subcommand);
    if !is_recovery {
        if classification == ProgramSubcommandClass::Write {
            return Ok(RecoveryGuardOutcome::Blocked {
                prior,
                next_read: registration.reconcile_subcommand.clone(),
            });
        }
        return Ok(RecoveryGuardOutcome::Allowed {
            prior_unknown: Some(prior),
        });
    }
    // `reconcile_subcommand` (read) binds to the newest unresolved run server-side
    // when no intent is supplied, and must still reject an explicit mismatched
    // `intent_id`. Every other recovery subcommand (including all recovery writes)
    // must repeat `prior.intent_id` verbatim.
    let intent_ok = if is_reconcile && classification == ProgramSubcommandClass::Read {
        supplied_intent_id.is_none() || supplied_intent_id == Some(prior.intent_id.as_str())
    } else {
        supplied_intent_id == Some(prior.intent_id.as_str())
    };
    if !intent_ok {
        return Ok(RecoveryGuardOutcome::IntentRequired {
            next_read: registration.reconcile_subcommand.clone(),
            prior,
        });
    }
    Ok(RecoveryGuardOutcome::Recovery {
        recovery_of: prior.run_id.clone(),
        resolved_intent_id: prior.intent_id.clone(),
        prior,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use zen_agent_domain::{ProgramRunRecord, SecurityDigest};
    use zen_agent_ports::{MarkProgramRunFinished, MarkProgramRunRunning, ProgramRunListFilter, ProgramRunStorePort};

    use super::*;

    fn digest(fill: char) -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
    }

    /// Minimal ledger fake: only the duplicate-write and unresolved-prior queries
    /// are meaningful here.
    struct FakeProgramRunStore {
        successful_write: Option<(String, String, String, SecurityDigest)>,
        unresolved: Option<ProgramRunRecord>,
        duplicate_queries: AtomicUsize,
    }

    impl FakeProgramRunStore {
        fn empty() -> Self {
            Self {
                successful_write: None,
                unresolved: None,
                duplicate_queries: AtomicUsize::new(0),
            }
        }

        fn with_successful_write(
            workspace_id: &str,
            session_id: &str,
            program_id: &str,
            argv_digest: SecurityDigest,
        ) -> Self {
            Self {
                successful_write: Some((
                    workspace_id.to_owned(),
                    session_id.to_owned(),
                    program_id.to_owned(),
                    argv_digest,
                )),
                unresolved: None,
                duplicate_queries: AtomicUsize::new(0),
            }
        }

        fn with_unresolved(record: ProgramRunRecord) -> Self {
            Self {
                successful_write: None,
                unresolved: Some(record),
                duplicate_queries: AtomicUsize::new(0),
            }
        }

        fn duplicate_queries(&self) -> usize {
            self.duplicate_queries.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl ProgramRunStorePort for FakeProgramRunStore {
        async fn insert_started(&self, _record: ProgramRunRecord) -> anyhow::Result<()> {
            anyhow::bail!("unexpected insert_started")
        }

        async fn mark_finished(&self, _update: MarkProgramRunFinished) -> anyhow::Result<bool> {
            anyhow::bail!("unexpected mark_finished")
        }

        async fn mark_running(&self, _update: MarkProgramRunRunning) -> anyhow::Result<bool> {
            anyhow::bail!("unexpected mark_running")
        }

        async fn reconcile_startup_started(
            &self,
            _finished_at: &str,
        ) -> anyhow::Result<Vec<ProgramRunRecord>> {
            anyhow::bail!("unexpected reconcile_startup_started")
        }

        async fn find_unresolved_unknown_run(
            &self,
            _workspace_id: &str,
            _session_id: &str,
            _program_id: &str,
        ) -> anyhow::Result<Option<ProgramRunRecord>> {
            Ok(self.unresolved.clone())
        }

        async fn has_succeeded_write_for_argv(
            &self,
            workspace_id: &str,
            session_id: &str,
            program_id: &str,
            argv_digest: &str,
        ) -> anyhow::Result<bool> {
            self.duplicate_queries.fetch_add(1, Ordering::SeqCst);
            Ok(self
                .successful_write
                .as_ref()
                .is_some_and(|(ws, session, program, digest)| {
                    ws == workspace_id
                        && session == session_id
                        && program == program_id
                        && digest.as_str() == argv_digest
                }))
        }

        async fn update_prior_link_recovery(
            &self,
            _prior_run_id: &str,
            _updated_link_json: &str,
        ) -> anyhow::Result<bool> {
            anyhow::bail!("unexpected update_prior_link_recovery")
        }

        async fn list_runs(
            &self,
            _filter: ProgramRunListFilter,
        ) -> anyhow::Result<Vec<ProgramRunRecord>> {
            anyhow::bail!("unexpected list_runs")
        }
    }

    #[test]
    fn write_lock_serializes_same_scope_and_allows_different_program_or_session() {
        let table = ProgramWriteLockTable::default();
        assert!(!table.is_write_in_flight("ws", "session-1", "anim"));

        let held = table
            .try_acquire("ws", "session-1", "anim")
            .expect("first write on a free scope must acquire");
        assert!(table.is_write_in_flight("ws", "session-1", "anim"));

        let error = table
            .try_acquire("ws", "session-1", "anim")
            .expect_err("second write on the same scope must be rejected");
        assert!(
            error.to_string().contains("program.write_in_flight"),
            "unexpected error: {error}"
        );
        assert!(
            table.is_write_in_flight("ws", "session-1", "anim"),
            "a failed second acquire must not release the original lock"
        );

        let other_session = table
            .try_acquire("ws", "session-2", "anim")
            .expect("a different session must not be blocked");
        let other_program = table
            .try_acquire("ws", "session-1", "other")
            .expect("a different program id must not be blocked");
        let other_workspace = table
            .try_acquire("ws-2", "session-1", "anim")
            .expect("a different workspace must not be blocked");
        assert!(table.is_write_in_flight("ws", "session-2", "anim"));
        assert!(table.is_write_in_flight("ws", "session-1", "other"));

        drop(held);
        assert!(!table.is_write_in_flight("ws", "session-1", "anim"));
        let reacquired = table
            .try_acquire("ws", "session-1", "anim")
            .expect("dropping the guard must release the scope");

        drop(reacquired);
        drop(other_session);
        drop(other_program);
        drop(other_workspace);
        assert!(!table.is_write_in_flight("ws", "session-1", "anim"));
        assert!(!table.is_write_in_flight("ws", "session-2", "anim"));
        assert!(!table.is_write_in_flight("ws", "session-1", "other"));
        assert!(!table.is_write_in_flight("ws-2", "session-1", "anim"));
    }

    #[test]
    fn write_lock_arg_key_allows_distinct_keys_and_serializes_same_or_global_star() {
        let table = ProgramWriteLockTable::default();
        let first = table
            .try_acquire_scoped("ws", "session-1", "anim", "item_1", 2)
            .expect("first resource key must acquire");
        let second = table
            .try_acquire_scoped("ws", "session-1", "anim", "item_2", 2)
            .expect("a distinct resource key must acquire under the concurrency cap");

        let third = table
            .try_acquire_scoped("ws", "session-1", "anim", "item_3", 2)
            .expect_err("exceeding max_concurrent_writes must fail with write_in_flight");
        assert!(
            third.to_string().contains("program.write_in_flight"),
            "unexpected error: {third}"
        );

        let same_key = table
            .try_acquire_scoped("ws", "session-1", "anim", "item_1", 2)
            .expect_err("the same resource key must stay mutually exclusive");
        assert!(
            same_key.to_string().contains("program.write_in_flight"),
            "unexpected error: {same_key}"
        );

        let global_while_local = table
            .try_acquire_scoped("ws", "session-1", "anim", "*", 2)
            .expect_err("global '*' must wait for every local resource lock");
        assert!(
            global_while_local
                .to_string()
                .contains("program.write_in_flight"),
            "unexpected error: {global_while_local}"
        );

        drop(first);
        drop(second);
        let global = table
            .try_acquire_scoped("ws", "session-1", "anim", "*", 1)
            .expect("global '*' must acquire once all local locks are released");

        let local_while_global = table
            .try_acquire_scoped("ws", "session-1", "anim", "item_1", 2)
            .expect_err("holding global '*' must reject every new local lock");
        assert!(
            local_while_global
                .to_string()
                .contains("program.write_in_flight"),
            "unexpected error: {local_while_global}"
        );

        drop(global);
        let reacquired = table
            .try_acquire_scoped("ws", "session-1", "anim", "item_1", 2)
            .expect("dropping global '*' must release the scope");
        drop(reacquired);
        assert!(!table.is_write_in_flight("ws", "session-1", "anim"));
    }

    #[tokio::test]
    async fn repeat_reason_blocks_duplicate_write_only_and_allows_read_polling() {
        let argv_digest = digest('a');
        let store =
            FakeProgramRunStore::with_successful_write("ws-1", "session-1", "anim", digest('a'));
        let scope = ProgramWriteScope {
            workspace_id: "ws-1",
            session_id: "session-1",
            program_id: "anim",
            argv_digest: &argv_digest,
        };

        let error = enforce_write_repeat_reason(&store, scope, ProgramSubcommandClass::Write, None)
            .await
            .expect_err("a duplicate write without repeat_reason must be rejected");
        assert!(
            error.to_string().contains("program.repeat_reason_required"),
            "unexpected error: {error}"
        );

        let error =
            enforce_write_repeat_reason(&store, scope, ProgramSubcommandClass::Write, Some("   "))
                .await
                .expect_err("a blank repeat_reason must not unlock a duplicate write");
        assert!(
            error.to_string().contains("program.repeat_reason_required"),
            "unexpected error: {error}"
        );

        enforce_write_repeat_reason(
            &store,
            scope,
            ProgramSubcommandClass::Write,
            Some("explicit retry after local timeout"),
        )
        .await
        .expect("a non-blank repeat_reason must allow the duplicate write");

        let queries_after_writes = store.duplicate_queries();
        assert_eq!(queries_after_writes, 3);

        for _ in 0..10 {
            enforce_write_repeat_reason(&store, scope, ProgramSubcommandClass::Read, None)
                .await
                .expect("read polling must never require repeat_reason");
        }
        assert_eq!(
            store.duplicate_queries(),
            queries_after_writes,
            "reads must never consult the duplicate-write ledger"
        );

        let unknown_argv = digest('b');
        enforce_write_repeat_reason(
            &store,
            ProgramWriteScope {
                argv_digest: &unknown_argv,
                ..scope
            },
            ProgramSubcommandClass::Write,
            None,
        )
        .await
        .expect("a write with no prior identical success must not require repeat_reason");

        // The bound is in BYTES (matching the tool input schema), not characters:
        // 256 ASCII bytes pass, 257 do not, and 129 two-byte chars are 258 bytes.
        let too_long = "z".repeat(257);
        let error = enforce_write_repeat_reason(
            &store,
            scope,
            ProgramSubcommandClass::Write,
            Some(&too_long),
        )
        .await
        .expect_err("a 257-byte repeat_reason must be rejected")
        .to_string();
        assert!(
            error.contains("program.repeat_reason_invalid"),
            "unexpected error: {error}"
        );
        enforce_write_repeat_reason(
            &store,
            scope,
            ProgramSubcommandClass::Write,
            Some(&"z".repeat(256)),
        )
        .await
        .expect("a 256-byte repeat_reason is within the schema bound");
        let multibyte_too_long = "é".repeat(129);
        let error = enforce_write_repeat_reason(
            &store,
            scope,
            ProgramSubcommandClass::Write,
            Some(&multibyte_too_long),
        )
        .await
        .expect_err("258 bytes of multi-byte text must be rejected")
        .to_string();
        assert!(
            error.contains("program.repeat_reason_invalid"),
            "the bound must count bytes, not characters: {error}"
        );
    }

    fn recovery_registration() -> ProgramRegistration {
        serde_json::from_value(serde_json::json!({
            "id": "anim",
            "display_name": "Fake Animation CLI",
            "executable": "anim",
            "executable_sha256": format!("sha256:{}", "a".repeat(64)),
            "cwd_relative": ".",
            "allowed_origins": ["local_interactive"],
            "timeout_secs": 5,
            "max_output_bytes": 65536,
            "max_stdin_bytes": 4096,
            "max_file_size_bytes": 16777216,
            "subcommands": {
                "pipeline status": "read",
                "pipeline reconcile": "read",
                "shot generate": "write",
                "pipeline resume": "write"
            },
            "reconcile_subcommand": "pipeline reconcile",
            "recovery_subcommands": ["pipeline resume"]
        }))
        .expect("recovery test registration")
    }

    fn unresolved_prior(intent_id: &str) -> ProgramRunRecord {
        ProgramRunRecord {
            run_id: "run_prior".to_owned(),
            workspace_id: "ws-1".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            program_id: "anim".to_owned(),
            registry_digest: digest('b'),
            subcommand: "shot generate".to_owned(),
            classification: ProgramSubcommandClass::Write,
            argv_json: "[\"shot\",\"generate\"]".to_owned(),
            argv_digest: digest('c'),
            intent_id: intent_id.to_owned(),
            recovery_of: None,
            state: zen_agent_domain::ProgramRunState::Finished,
            outcome: Some(zen_agent_domain::ProgramOutcome::OutcomeUnknown),
            exit_code: Some(8),
            elapsed_ms: Some(12),
            link_json: None,
            handle_id: None,
            artifact_refs_json: None,
            started_at: "2026-12-14T00:00:00Z".to_owned(),
            finished_at: Some("2026-12-14T00:00:01Z".to_owned()),
        }
    }

    #[tokio::test]
    async fn recovery_guard_blocks_non_recovery_write_and_allows_read_polling() {
        let reg = recovery_registration();
        let store = FakeProgramRunStore::with_unresolved(unresolved_prior("intent_prior"));

        let blocked = evaluate_recovery_guard(
            &store,
            &reg,
            "ws-1",
            "session-1",
            "shot generate",
            ProgramSubcommandClass::Write,
            None,
        )
        .await
        .expect("guard evaluation");
        match blocked {
            RecoveryGuardOutcome::Blocked { prior, next_read } => {
                assert_eq!(prior.run_id, "run_prior");
                assert_eq!(next_read.as_deref(), Some("pipeline reconcile"));
            }
            other => panic!("a non-recovery write must be blocked, got {other:?}"),
        }

        let poll = evaluate_recovery_guard(
            &store,
            &reg,
            "ws-1",
            "session-1",
            "pipeline status",
            ProgramSubcommandClass::Read,
            None,
        )
        .await
        .expect("guard evaluation");
        match poll {
            RecoveryGuardOutcome::Allowed {
                prior_unknown: Some(prior),
            } => assert_eq!(prior.run_id, "run_prior"),
            other => panic!("read polling must stay allowed with prior context, got {other:?}"),
        }

        let no_prior = FakeProgramRunStore::empty();
        let allowed = evaluate_recovery_guard(
            &no_prior,
            &reg,
            "ws-1",
            "session-1",
            "shot generate",
            ProgramSubcommandClass::Write,
            None,
        )
        .await
        .expect("guard evaluation");
        assert_eq!(
            allowed,
            RecoveryGuardOutcome::Allowed {
                prior_unknown: None
            }
        );
    }

    #[tokio::test]
    async fn recovery_guard_demands_the_prior_intent_and_binds_recovery_of_server_side() {
        let reg = recovery_registration();
        let store = FakeProgramRunStore::with_unresolved(unresolved_prior("intent_prior"));

        for supplied in [None, Some("intent_other")] {
            let missing = evaluate_recovery_guard(
                &store,
                &reg,
                "ws-1",
                "session-1",
                "pipeline resume",
                ProgramSubcommandClass::Write,
                supplied,
            )
            .await
            .expect("guard evaluation");
            match missing {
                RecoveryGuardOutcome::IntentRequired { prior, .. } => {
                    assert_eq!(prior.intent_id, "intent_prior");
                }
                other => panic!("a recovery write must demand the prior intent, got {other:?}"),
            }
        }

        let bound = evaluate_recovery_guard(
            &store,
            &reg,
            "ws-1",
            "session-1",
            "pipeline resume",
            ProgramSubcommandClass::Write,
            Some("intent_prior"),
        )
        .await
        .expect("guard evaluation");
        assert_eq!(bound.recovery_of(), Some("run_prior"));
        match bound {
            RecoveryGuardOutcome::Recovery {
                prior,
                resolved_intent_id,
                ..
            } => {
                assert_eq!(prior.run_id, "run_prior");
                assert_eq!(resolved_intent_id, "intent_prior");
            }
            other => panic!("a matching recovery write must be admitted, got {other:?}"),
        }

        // A pure-read reconcile is bound server-side even without an intent, or
        // when the caller echoes the prior intent; an explicit mismatched intent
        // must fail closed with IntentRequired.
        let reconcile = evaluate_recovery_guard(
            &store,
            &reg,
            "ws-1",
            "session-1",
            "pipeline reconcile",
            ProgramSubcommandClass::Read,
            None,
        )
        .await
        .expect("guard evaluation");
        assert_eq!(reconcile.recovery_of(), Some("run_prior"));

        let reconcile_matching = evaluate_recovery_guard(
            &store,
            &reg,
            "ws-1",
            "session-1",
            "pipeline reconcile",
            ProgramSubcommandClass::Read,
            Some("intent_prior"),
        )
        .await
        .expect("guard evaluation");
        assert_eq!(reconcile_matching.recovery_of(), Some("run_prior"));

        let reconcile_mismatched = evaluate_recovery_guard(
            &store,
            &reg,
            "ws-1",
            "session-1",
            "pipeline reconcile",
            ProgramSubcommandClass::Read,
            Some("intent_wrong"),
        )
        .await
        .expect("guard evaluation");
        assert!(
            matches!(
                reconcile_mismatched,
                RecoveryGuardOutcome::IntentRequired { .. }
            ),
            "reconcile with mismatched explicit intent_id must be rejected, got {reconcile_mismatched:?}"
        );

        let mut read_recovery_reg = reg;
        read_recovery_reg
            .subcommands
            .insert("pipeline verify".to_owned(), ProgramSubcommandClass::Read);
        read_recovery_reg
            .recovery_subcommands
            .push("pipeline verify".to_owned());
        let missing_recovery_read_intent = evaluate_recovery_guard(
            &store,
            &read_recovery_reg,
            "ws-1",
            "session-1",
            "pipeline verify",
            ProgramSubcommandClass::Read,
            None,
        )
        .await
        .expect("guard evaluation");
        assert!(
            matches!(
                missing_recovery_read_intent,
                RecoveryGuardOutcome::IntentRequired { .. }
            ),
            "non-reconcile recovery_subcommand must demand prior intent_id, got {missing_recovery_read_intent:?}"
        );
    }
}
