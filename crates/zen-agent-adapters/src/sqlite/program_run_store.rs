//! Durable `program_runs_v1` ledger mapping for managed fixed-program runs.
//!
//! The table is additive: [`super::schema::apply_schema`] creates it with
//! `CREATE TABLE IF NOT EXISTS` / `CREATE INDEX IF NOT EXISTS` only, and no
//! existing table is touched.

use anyhow::{bail, Result};
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use zen_agent_domain::{
    ProgramOutcome, ProgramRunRecord, ProgramRunState, ProgramSubcommandClass, SecurityDigest,
};
use zen_agent_ports::{
    MarkProgramRunFinished, MarkProgramRunRunning, ProgramRunListFilter, ProgramRunStorePort,
};

use super::SqliteRuntimeStateStore;

/// Every `program_runs_v1` column in DDL order, shared by all row reads.
const PROGRAM_RUN_COLUMNS: &str = "run_id, workspace_id, session_id, task_id, program_id, \
     registry_digest, subcommand, classification, argv_json, argv_digest, intent_id, recovery_of, \
     state, outcome, exit_code, elapsed_ms, link_json, handle_id, artifact_refs_json, started_at, \
     finished_at";

const DEFAULT_LIST_LIMIT: u32 = 50;
const MAX_LIST_LIMIT: u32 = 200;
const MAX_UNRESOLVED_SCAN: u32 = 200;

/// Records converted by the automatic startup reconciliation, pending the
/// single-shot audit hand-off to the Task 8 runtime builder.
pub(crate) type StartupReconciledRuns = Mutex<Option<Vec<ProgramRunRecord>>>;

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn empty_startup_reconciled_runs() -> Arc<StartupReconciledRuns> {
    Arc::new(Mutex::new(None))
}

/// Stores the records converted by `connect_v0200_fenced`'s automatic
/// reconciliation, replacing any records that were not taken earlier.
pub(super) fn retain_startup_reconciled_runs(
    slot: &StartupReconciledRuns,
    records: Vec<ProgramRunRecord>,
) {
    *lock_unpoisoned(slot) = Some(records);
}

/// Program runs currently executing in this process.
///
/// Startup reconciliation must never convert a run that a live store in this
/// process still owns, even when a second store opens the same database. The
/// `ProfileOwner` profile-directory lock gives cross-process exclusivity, but it
/// is not keyed to the database URL, so the store itself has to recognize its
/// own in-flight runs.
static LIVE_PROGRAM_RUN_IDS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn live_program_run_ids() -> &'static Mutex<HashSet<String>> {
    LIVE_PROGRAM_RUN_IDS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Per-store handle over the process-local live-run registry.
///
/// Clones share one scope; when the last owner drops its entries are removed, so
/// a store that disappears without finishing a run no longer shields the row
/// from the next startup reconciliation (which is how a process crash is
/// modelled).
#[derive(Debug)]
pub(crate) struct LiveProgramRunScope {
    run_ids: Mutex<HashSet<String>>,
}

impl LiveProgramRunScope {
    fn new() -> Self {
        Self {
            run_ids: Mutex::new(HashSet::new()),
        }
    }

    fn register(&self, run_id: &str) {
        let mut local = lock_unpoisoned(&self.run_ids);
        if local.insert(run_id.to_owned()) {
            lock_unpoisoned(live_program_run_ids()).insert(run_id.to_owned());
        }
    }

    fn release(&self, run_id: &str) {
        let mut local = lock_unpoisoned(&self.run_ids);
        if local.remove(run_id) {
            lock_unpoisoned(live_program_run_ids()).remove(run_id);
        }
    }
}

impl Drop for LiveProgramRunScope {
    fn drop(&mut self) {
        let local = self
            .run_ids
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if local.is_empty() {
            return;
        }
        let mut global = lock_unpoisoned(live_program_run_ids());
        for run_id in local.drain() {
            global.remove(&run_id);
        }
    }
}

fn is_live_run(run_id: &str) -> bool {
    lock_unpoisoned(live_program_run_ids()).contains(run_id)
}

pub(super) fn new_live_program_run_scope() -> Arc<LiveProgramRunScope> {
    Arc::new(LiveProgramRunScope::new())
}

fn parse_classification(value: &str) -> Result<ProgramSubcommandClass> {
    match value {
        "read" => Ok(ProgramSubcommandClass::Read),
        "write" => Ok(ProgramSubcommandClass::Write),
        other => bail!("unknown program run classification: {other}"),
    }
}

fn map_row(row: SqliteRow) -> Result<ProgramRunRecord> {
    Ok(ProgramRunRecord {
        run_id: row.try_get("run_id")?,
        workspace_id: row.try_get("workspace_id")?,
        session_id: row.try_get("session_id")?,
        task_id: row.try_get("task_id")?,
        program_id: row.try_get("program_id")?,
        registry_digest: SecurityDigest::parse(row.try_get::<&str, _>("registry_digest")?)?,
        subcommand: row.try_get("subcommand")?,
        classification: parse_classification(row.try_get::<&str, _>("classification")?)?,
        argv_json: row.try_get("argv_json")?,
        argv_digest: SecurityDigest::parse(row.try_get::<&str, _>("argv_digest")?)?,
        intent_id: row.try_get("intent_id")?,
        recovery_of: row.try_get("recovery_of")?,
        state: ProgramRunState::parse_canonical(row.try_get::<&str, _>("state")?)?,
        outcome: row
            .try_get::<Option<&str>, _>("outcome")?
            .map(ProgramOutcome::parse_canonical)
            .transpose()?,
        exit_code: row.try_get("exit_code")?,
        elapsed_ms: row
            .try_get::<Option<i64>, _>("elapsed_ms")?
            .map(u64::try_from)
            .transpose()?,
        link_json: row.try_get("link_json")?,
        handle_id: row.try_get("handle_id")?,
        artifact_refs_json: row.try_get("artifact_refs_json")?,
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
    })
}

/// Reports whether a stored link still leaves the run open for recovery.
///
/// Closing a link is fail-closed: it requires a non-empty `lastRecoveryRunId`
/// and a `lastObservation` in the explicit reconciliation-closing whitelist
/// (`succeeded` or `not_found`). Error/blocker outcomes (`failed`,
/// `service_unavailable`, `auth_denied`, `invalid`, `conflict`, `blocked`,
/// `approval_required`) and ambiguous outcomes (`outcome_unknown`,
/// `local_timeout`, `interrupted`) all keep the prior run unresolved so a
/// failed reconcile can never silently unlock duplicate paid writes.
fn link_is_unresolved(link_json: Option<&str>) -> bool {
    let Some(raw) = link_json else {
        return true;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return true;
    };
    let Some(link) = value.as_object() else {
        return true;
    };
    let has_recovery_run = link
        .get("lastRecoveryRunId")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|value| !value.is_empty());
    let observation_is_closed = link
        .get("lastObservation")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| ProgramOutcome::parse_canonical(value).ok())
        .is_some_and(|outcome| {
            matches!(
                outcome,
                ProgramOutcome::Succeeded | ProgramOutcome::NotFound
            )
        });
    !has_recovery_run || !observation_is_closed
}

/// Atomically closes every live (`STARTED` or `RUNNING`) row orphaned by a
/// previous process.
async fn reconcile(pool: &SqlitePool, finished_at: &str) -> Result<Vec<ProgramRunRecord>> {
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows = sqlx::query(&format!(
        "SELECT {PROGRAM_RUN_COLUMNS} FROM program_runs_v1 \
         WHERE state IN ('STARTED', 'RUNNING') ORDER BY started_at ASC, rowid ASC"
    ))
    .fetch_all(&mut *transaction)
    .await?;

    let mut reconciled = Vec::with_capacity(rows.len());
    for row in rows {
        let mut record = map_row(row)?;
        // A run this process is still executing is not an orphan: never convert
        // it, even when a second store opened the same database.
        if is_live_run(&record.run_id) {
            continue;
        }
        let affected = sqlx::query(
            "UPDATE program_runs_v1 \
             SET state = 'FINISHED', outcome = 'outcome_unknown', finished_at = ? \
             WHERE run_id = ? AND state IN ('STARTED', 'RUNNING')",
        )
        .bind(finished_at)
        .bind(&record.run_id)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        if affected != 1 {
            bail!(
                "program run {} left a live state while startup reconciliation held the write lock",
                record.run_id
            );
        }
        record.state = ProgramRunState::Finished;
        record.outcome = Some(ProgramOutcome::OutcomeUnknown);
        record.finished_at = Some(finished_at.to_owned());
        reconciled.push(record);
    }
    transaction.commit().await?;
    Ok(reconciled)
}

/// Closes leftover `STARTED` rows during `connect_v0200_fenced` and returns the
/// runs converted to `FINISHED / outcome_unknown` so they can be audited.
pub(super) async fn reconcile_leftover_started_runs(
    pool: &SqlitePool,
    finished_at: &str,
) -> Result<Vec<ProgramRunRecord>> {
    reconcile(pool, finished_at).await
}

impl SqliteRuntimeStateStore {
    /// Drains the records converted by the automatic startup reconciliation
    /// performed inside [`SqliteRuntimeStateStore::connect_v0200_fenced`].
    ///
    /// Each record carries the exact pre-reconciliation field values with
    /// `state = FINISHED`, `outcome = outcome_unknown`, and the process startup
    /// `finished_at`, so the Task 8 runtime builder can emit one
    /// `program.run.unknown` audit event per converted run. Draining keeps the
    /// audit hand-off single-shot: a second call returns an empty vector.
    pub async fn take_startup_reconciled_runs(&self) -> Vec<ProgramRunRecord> {
        lock_unpoisoned(&self.startup_reconciled_runs)
            .take()
            .unwrap_or_default()
    }
}

#[async_trait]
impl ProgramRunStorePort for SqliteRuntimeStateStore {
    async fn insert_started(&self, record: ProgramRunRecord) -> Result<()> {
        if record.state != ProgramRunState::Started {
            bail!(
                "insert_started requires a STARTED program run; run {} is {}",
                record.run_id,
                record.state.as_str()
            );
        }
        // A freshly admitted row can carry neither a background handle nor
        // offloaded artifacts: both are produced only by later lifecycle steps.
        if record.handle_id.is_some() || record.artifact_refs_json.is_some() {
            bail!(
                "insert_started rejects pre-populated handle/artifact fields for run {}",
                record.run_id
            );
        }
        sqlx::query(
            "INSERT INTO program_runs_v1 (\
                 run_id, workspace_id, session_id, task_id, program_id, registry_digest, \
                 subcommand, classification, argv_json, argv_digest, intent_id, recovery_of, \
                 state, outcome, exit_code, elapsed_ms, link_json, started_at, finished_at\
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&record.run_id)
        .bind(&record.workspace_id)
        .bind(&record.session_id)
        .bind(&record.task_id)
        .bind(&record.program_id)
        .bind(record.registry_digest.as_str())
        .bind(&record.subcommand)
        .bind(record.classification.as_str())
        .bind(&record.argv_json)
        .bind(record.argv_digest.as_str())
        .bind(&record.intent_id)
        .bind(&record.recovery_of)
        .bind(record.state.as_str())
        .bind(record.outcome.map(ProgramOutcome::as_str))
        .bind(record.exit_code)
        .bind(record.elapsed_ms.map(i64::try_from).transpose()?)
        .bind(&record.link_json)
        .bind(&record.started_at)
        .bind(&record.finished_at)
        .execute(&self.pool)
        .await?;
        // Registered only once the row is durable: from now on a second store in
        // this process must not mistake the in-flight run for a crash orphan.
        self.live_program_runs.register(&record.run_id);
        Ok(())
    }

    async fn mark_finished(&self, update: MarkProgramRunFinished) -> Result<bool> {
        let affected = sqlx::query(
            "UPDATE program_runs_v1 \
             SET state = 'FINISHED', outcome = ?, exit_code = ?, elapsed_ms = ?, \
                 link_json = ?, artifact_refs_json = ?, finished_at = ? \
             WHERE run_id = ? AND state IN ('STARTED', 'RUNNING')",
        )
        .bind(update.outcome.as_str())
        .bind(update.exit_code)
        .bind(i64::try_from(update.elapsed_ms)?)
        .bind(&update.link_json)
        .bind(&update.artifact_refs_json)
        .bind(&update.finished_at)
        .bind(&update.run_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if affected == 1 {
            self.live_program_runs.release(&update.run_id);
        }
        Ok(affected == 1)
    }

    async fn mark_running(&self, update: MarkProgramRunRunning) -> Result<bool> {
        if update.handle_id.is_empty()
            || update.handle_id.len() > 128
            || !update
                .handle_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            bail!("handle_id must match ^[A-Za-z0-9_-]{{1,128}}$");
        }
        // Only a run this process actually owns may be promoted. Converting a
        // reconciled crash orphan to RUNNING would resurrect an unknown outcome.
        if !is_live_run(&update.run_id) {
            bail!(
                "program run {} is not live in this process",
                update.run_id
            );
        }
        let affected = sqlx::query(
            "UPDATE program_runs_v1 SET state = 'RUNNING', handle_id = ? \
             WHERE run_id = ? AND state = 'STARTED'",
        )
        .bind(&update.handle_id)
        .bind(&update.run_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected == 1)
    }

    async fn reconcile_startup_started(&self, finished_at: &str) -> Result<Vec<ProgramRunRecord>> {
        reconcile(&self.pool, finished_at).await
    }

    async fn find_unresolved_unknown_run(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
    ) -> Result<Option<ProgramRunRecord>> {
        let rows = sqlx::query(&format!(
            "SELECT {PROGRAM_RUN_COLUMNS} FROM program_runs_v1 \
             WHERE workspace_id = ? AND session_id = ? AND program_id = ? \
               AND state = 'FINISHED' \
               AND (outcome = 'outcome_unknown' \
                    OR (classification = 'write' AND outcome IN ('interrupted', 'local_timeout'))) \
             ORDER BY started_at DESC, rowid DESC LIMIT {MAX_UNRESOLVED_SCAN}"
        ))
        .bind(workspace_id)
        .bind(session_id)
        .bind(program_id)
        .fetch_all(&self.read_pool)
        .await?;

        for row in rows {
            let record = map_row(row)?;
            if link_is_unresolved(record.link_json.as_deref()) {
                return Ok(Some(record));
            }
        }
        Ok(None)
    }

    async fn has_succeeded_write_for_argv(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
        argv_digest: &str,
    ) -> Result<bool> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM program_runs_v1 \
             WHERE workspace_id = ? AND session_id = ? AND program_id = ? AND argv_digest = ? \
               AND classification = 'write' AND state = 'FINISHED' AND outcome = 'succeeded')",
        )
        .bind(workspace_id)
        .bind(session_id)
        .bind(program_id)
        .bind(argv_digest)
        .fetch_one(&self.read_pool)
        .await?;
        Ok(exists)
    }

    async fn update_prior_link_recovery(
        &self,
        prior_run_id: &str,
        updated_link_json: &str,
    ) -> Result<bool> {
        let affected = sqlx::query("UPDATE program_runs_v1 SET link_json = ? WHERE run_id = ?")
            .bind(updated_link_json)
            .bind(prior_run_id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(affected == 1)
    }

    async fn list_runs(&self, filter: ProgramRunListFilter) -> Result<Vec<ProgramRunRecord>> {
        let limit = if filter.limit == 0 {
            DEFAULT_LIST_LIMIT
        } else {
            filter.limit.min(MAX_LIST_LIMIT)
        };

        let mut query = QueryBuilder::<Sqlite>::new(format!(
            "SELECT {PROGRAM_RUN_COLUMNS} FROM program_runs_v1"
        ));
        query.push(" WHERE 1 = 1");
        if let Some(workspace_id) = filter.workspace_id.as_ref() {
            query.push(" AND workspace_id = ").push_bind(workspace_id);
        }
        if let Some(session_id) = filter.session_id.as_ref() {
            query.push(" AND session_id = ").push_bind(session_id);
        }
        if let Some(program_id) = filter.program_id.as_ref() {
            query.push(" AND program_id = ").push_bind(program_id);
        }
        if let Some(intent_id) = filter.intent_id.as_ref() {
            query.push(" AND intent_id = ").push_bind(intent_id);
        }
        query
            .push(" ORDER BY started_at DESC, rowid DESC LIMIT ")
            .push_bind(i64::from(limit));

        let rows = query.build().fetch_all(&self.read_pool).await?;
        rows.into_iter().map(map_row).collect()
    }
}
