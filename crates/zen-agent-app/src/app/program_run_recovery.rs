//! Session-scoped managed-program write serialization and duplicate-write guards.
//!
//! Two independent guards prevent a session from dispatching a second managed
//! `write` while one is still running, and from silently repeating a `write`
//! argv that already reached a successful terminal state:
//!
//! * [`ProgramWriteLockTable`] serializes writes per `(workspace, session,
//!   program)` with an RAII [`ProgramWriteLockGuard`] released on drop.
//! * [`enforce_write_repeat_reason`] consults the durable `program_runs_v1`
//!   ledger and demands an explicit non-blank `repeat_reason` for a duplicate
//!   successful write argv. `read` classification never consults the ledger.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex, MutexGuard},
};

use anyhow::{ensure, Result};
use zen_agent_domain::{ProgramSubcommandClass, SecurityDigest};
use zen_agent_ports::ProgramRunStorePort;

/// One serialized write scope: `(workspace_id, session_id, program_id)`.
type ProgramWriteLockKey = (String, String, String);

/// In-process registry of managed-program writes currently in flight.
///
/// The table is shared by cloning the `Arc` it wraps; the unit of exclusion is
/// exactly one `(workspace, session, program)` triple, so unrelated sessions and
/// programs never block each other.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProgramWriteLockTable {
    held: Arc<Mutex<HashSet<ProgramWriteLockKey>>>,
}

impl ProgramWriteLockTable {
    /// Acquires the write scope, or fails with `program.write_in_flight`.
    ///
    /// The returned guard releases the scope when dropped, including on every
    /// early-return error path in the caller.
    // Task 10 acquires this before dispatching the approved continuation.
    #[allow(dead_code)]
    pub(crate) fn try_acquire(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
    ) -> Result<ProgramWriteLockGuard> {
        let key = (
            workspace_id.to_owned(),
            session_id.to_owned(),
            program_id.to_owned(),
        );
        let mut held = self.lock_held();
        ensure!(!held.contains(&key), "program.write_in_flight");
        held.insert(key.clone());
        Ok(ProgramWriteLockGuard {
            table: self.clone(),
            key: Some(key),
        })
    }

    /// Reports whether the exact scope currently holds the write lock.
    pub(crate) fn is_write_in_flight(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
    ) -> bool {
        self.lock_held().contains(&(
            workspace_id.to_owned(),
            session_id.to_owned(),
            program_id.to_owned(),
        ))
    }

    fn lock_held(&self) -> MutexGuard<'_, HashSet<ProgramWriteLockKey>> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn release(&self, key: &ProgramWriteLockKey) {
        self.lock_held().remove(key);
    }
}

/// RAII guard returned by [`ProgramWriteLockTable::try_acquire`].
#[derive(Debug)]
pub(crate) struct ProgramWriteLockGuard {
    table: ProgramWriteLockTable,
    key: Option<ProgramWriteLockKey>,
}

impl Drop for ProgramWriteLockGuard {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            self.table.release(&key);
        }
    }
}

/// Scope of one candidate managed-program invocation in the durable ledger.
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
/// stay unbounded. This pure predicate backs both the store-backed enforcement
/// and the unit tests.
pub(crate) fn check_write_repeat_reason(
    classification: ProgramSubcommandClass,
    prior_write_succeeded: bool,
    repeat_reason: Option<&str>,
) -> Result<()> {
    if classification != ProgramSubcommandClass::Write || !prior_write_succeeded {
        return Ok(());
    }
    ensure!(
        repeat_reason.is_some_and(|reason| !reason.trim().is_empty()),
        "program.repeat_reason_required"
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use zen_agent_domain::{ProgramRunRecord, SecurityDigest};
    use zen_agent_ports::{MarkProgramRunFinished, ProgramRunListFilter, ProgramRunStorePort};

    use super::*;

    fn digest(fill: char) -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
    }

    /// Minimal ledger fake: only the duplicate-write query is meaningful here.
    struct FakeProgramRunStore {
        successful_write: Option<(String, String, String, SecurityDigest)>,
        duplicate_queries: AtomicUsize,
    }

    impl FakeProgramRunStore {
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
            anyhow::bail!("unexpected find_unresolved_unknown_run")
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
    }
}
