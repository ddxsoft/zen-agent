//! Durable `program_runs_v1` ledger mapping for managed fixed-program runs.
//!
//! The table is additive: [`super::schema::apply_schema`] creates it with
//! `CREATE TABLE IF NOT EXISTS` / `CREATE INDEX IF NOT EXISTS` only, and no
//! existing table is touched.

use anyhow::{bail, Result};
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};
use zen_agent_domain::{
    ProgramOutcome, ProgramRunRecord, ProgramRunState, ProgramSubcommandClass, SecurityDigest,
};
use zen_agent_ports::{MarkProgramRunFinished, ProgramRunListFilter, ProgramRunStorePort};

use super::SqliteRuntimeStateStore;

/// Every `program_runs_v1` column in DDL order, shared by all row reads.
const PROGRAM_RUN_COLUMNS: &str = "run_id, workspace_id, session_id, task_id, program_id, \
     registry_digest, subcommand, classification, argv_json, argv_digest, intent_id, recovery_of, \
     state, outcome, exit_code, elapsed_ms, link_json, started_at, finished_at";

const DEFAULT_LIST_LIMIT: u32 = 50;
const MAX_LIST_LIMIT: u32 = 200;

/// Observations that have not yet been closed out by a reconciling run.
const OPEN_LAST_OBSERVATIONS: [&str; 3] = ["outcome_unknown", "interrupted", "local_timeout"];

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
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
    })
}

/// Reports whether a stored link still leaves the run open for recovery.
///
/// Missing or malformed link JSON is treated as unresolved so a corrupted
/// ledger row can never silently unblock a new write.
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
    let observation_is_open = link
        .get("lastObservation")
        .and_then(serde_json::Value::as_str)
        .is_none_or(|value| OPEN_LAST_OBSERVATIONS.contains(&value));
    !has_recovery_run || observation_is_open
}

/// Atomically closes every `STARTED` row orphaned by a previous process.
async fn reconcile(pool: &SqlitePool, finished_at: &str) -> Result<Vec<ProgramRunRecord>> {
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows = sqlx::query(&format!(
        "SELECT {PROGRAM_RUN_COLUMNS} FROM program_runs_v1 \
         WHERE state = 'STARTED' ORDER BY started_at ASC, rowid ASC"
    ))
    .fetch_all(&mut *transaction)
    .await?;

    let mut reconciled = Vec::with_capacity(rows.len());
    for row in rows {
        let mut record = map_row(row)?;
        let affected = sqlx::query(
            "UPDATE program_runs_v1 \
             SET state = 'FINISHED', outcome = 'outcome_unknown', finished_at = ? \
             WHERE run_id = ? AND state = 'STARTED'",
        )
        .bind(finished_at)
        .bind(&record.run_id)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        if affected != 1 {
            bail!(
                "program run {} left STARTED while startup reconciliation held the write lock",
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

/// Closes leftover `STARTED` rows during `connect_v0200_fenced`, returning the
/// number of runs converted to `FINISHED / outcome_unknown`.
pub(super) async fn reconcile_leftover_started_runs(
    pool: &SqlitePool,
    finished_at: &str,
) -> Result<usize> {
    Ok(reconcile(pool, finished_at).await?.len())
}

#[async_trait]
impl ProgramRunStorePort for SqliteRuntimeStateStore {
    async fn insert_started(&self, record: ProgramRunRecord) -> Result<()> {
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
        Ok(())
    }

    async fn mark_finished(&self, update: MarkProgramRunFinished) -> Result<bool> {
        let affected = sqlx::query(
            "UPDATE program_runs_v1 \
             SET state = 'FINISHED', outcome = ?, exit_code = ?, elapsed_ms = ?, \
                 link_json = ?, finished_at = ? \
             WHERE run_id = ? AND state = 'STARTED'",
        )
        .bind(update.outcome.as_str())
        .bind(update.exit_code)
        .bind(i64::try_from(update.elapsed_ms)?)
        .bind(&update.link_json)
        .bind(&update.finished_at)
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
             ORDER BY started_at DESC, rowid DESC"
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
