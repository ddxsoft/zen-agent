use anyhow::Result;
use async_trait::async_trait;
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::RetrievalError;
use zen_agent_ports::{
    ResearchDispatchCheck, ResearchEvidenceRef, ResearchRunCall, ResearchRunKey,
    ResearchRunStorePort, ResearchRunUsage, RESEARCH_DURATION_MINUTES, RESEARCH_MAX_BATCH_ITEMS,
    RESEARCH_MAX_EVIDENCE, RESEARCH_MAX_MODEL_STEPS, RESEARCH_MAX_PAGES, RESEARCH_MAX_ROUNDS,
    RESEARCH_MAX_UNITS,
};

use super::SqliteRuntimeStateStore;

pub(super) async fn apply_schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS research_runs (
            task_id TEXT PRIMARY KEY NOT NULL,
            workspace_id TEXT NOT NULL,
            owner_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            turn_id TEXT NOT NULL,
            started_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            ended_at INTEGER,
            rounds_used INTEGER NOT NULL DEFAULT 0,
            last_extract_round INTEGER NOT NULL DEFAULT 0,
            extractions_used INTEGER NOT NULL DEFAULT 0,
            pages_used INTEGER NOT NULL DEFAULT 0,
            model_steps_used INTEGER NOT NULL DEFAULT 0,
            reserved_units INTEGER NOT NULL DEFAULT 0,
            dispatched_units INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS research_run_calls (
            task_id TEXT NOT NULL REFERENCES research_runs(task_id) ON DELETE CASCADE,
            call_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            PRIMARY KEY (task_id, call_id)
        );
        CREATE TABLE IF NOT EXISTS research_run_parts (
            task_id TEXT NOT NULL,
            call_id TEXT NOT NULL,
            part_index INTEGER NOT NULL,
            units INTEGER NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('reserved', 'dispatched', 'released')),
            PRIMARY KEY (task_id, call_id, part_index),
            FOREIGN KEY (task_id, call_id) REFERENCES research_run_calls(task_id, call_id)
                ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS research_run_search_sources (
            task_id TEXT NOT NULL REFERENCES research_runs(task_id) ON DELETE CASCADE,
            url TEXT NOT NULL,
            PRIMARY KEY (task_id, url)
        );
        CREATE TABLE IF NOT EXISTS research_run_snapshots (
            task_id TEXT NOT NULL,
            call_id TEXT NOT NULL,
            snapshot_id TEXT NOT NULL,
            PRIMARY KEY (task_id, snapshot_id),
            FOREIGN KEY (task_id, call_id) REFERENCES research_run_calls(task_id, call_id)
                ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS research_run_extract_origins (
            task_id TEXT NOT NULL,
            call_id TEXT NOT NULL,
            snapshot_id TEXT NOT NULL,
            url TEXT NOT NULL,
            PRIMARY KEY (task_id, snapshot_id, url),
            FOREIGN KEY (task_id, call_id) REFERENCES research_run_calls(task_id, call_id)
                ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS research_run_evidence (
            task_id TEXT NOT NULL,
            call_id TEXT NOT NULL,
            evidence_id TEXT NOT NULL,
            reference_json TEXT NOT NULL,
            PRIMARY KEY (task_id, evidence_id),
            FOREIGN KEY (task_id, call_id) REFERENCES research_run_calls(task_id, call_id)
                ON DELETE CASCADE
        );",
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(FromRow)]
struct RunRow {
    workspace_id: String,
    owner_id: String,
    session_id: String,
    turn_id: String,
    started_at: i64,
    expires_at: i64,
    ended_at: Option<i64>,
    rounds_used: u32,
    last_extract_round: u32,
    extractions_used: u32,
    pages_used: u32,
    model_steps_used: u32,
    reserved_units: u32,
    dispatched_units: u32,
}

impl RunRow {
    fn ensure_active(&self, now: OffsetDateTime) -> Result<()> {
        if self.ended_at.is_some() {
            return Err(unavailable());
        }
        if now.unix_timestamp() >= self.expires_at {
            return Err(RetrievalError::new("research.deadline").into());
        }
        Ok(())
    }

    fn usage(self) -> Result<ResearchRunUsage> {
        Ok(ResearchRunUsage {
            started_at: OffsetDateTime::from_unix_timestamp(self.started_at)?,
            expires_at: OffsetDateTime::from_unix_timestamp(self.expires_at)?,
            ended_at: self
                .ended_at
                .map(OffsetDateTime::from_unix_timestamp)
                .transpose()?,
            rounds_used: self.rounds_used,
            extractions_used: self.extractions_used,
            pages_used: self.pages_used,
            model_steps_used: self.model_steps_used,
            reserved_units: self.reserved_units,
            dispatched_units: self.dispatched_units,
        })
    }
}

fn unavailable() -> anyhow::Error {
    RetrievalError::new("research.state_unavailable").into()
}

fn round_limit() -> anyhow::Error {
    RetrievalError::new("research.round_limit").into()
}

async fn load(conn: &mut SqliteConnection, key: &ResearchRunKey) -> Result<Option<RunRow>> {
    let row = sqlx::query_as::<_, RunRow>("SELECT * FROM research_runs WHERE task_id = ?")
        .bind(&key.task_id)
        .fetch_optional(conn)
        .await?;
    if row.as_ref().is_some_and(|row| {
        row.workspace_id != key.workspace_id
            || row.owner_id != key.owner_id
            || row.session_id != key.session_id
            || row.turn_id != key.turn_id
    }) {
        return Err(RetrievalError::new("research.source_out_of_scope").into());
    }
    Ok(row)
}

async fn load_active(
    conn: &mut SqliteConnection,
    key: &ResearchRunKey,
    now: OffsetDateTime,
) -> Result<RunRow> {
    let row = load(conn, key).await?.ok_or_else(unavailable)?;
    row.ensure_active(now)?;
    Ok(row)
}

async fn release_parts(
    conn: &mut SqliteConnection,
    task_id: &str,
    call_id: Option<&str>,
) -> Result<()> {
    let released: Vec<u32> = sqlx::query_scalar(
        "UPDATE research_run_parts SET state = 'released'
         WHERE task_id = ? AND (? IS NULL OR call_id = ?) AND state = 'reserved'
         RETURNING units",
    )
    .bind(task_id)
    .bind(call_id)
    .bind(call_id)
    .fetch_all(&mut *conn)
    .await?;
    let units: u32 = released.into_iter().sum();
    // Clamp: a concurrent recovery of an expired run may already have zeroed the
    // column, and a negative value would fail the `u32` decode on the next read.
    sqlx::query(
        "UPDATE research_runs SET reserved_units = MAX(reserved_units - ?, 0) WHERE task_id = ?",
    )
    .bind(units)
    .bind(task_id)
    .execute(conn)
    .await?;
    Ok(())
}

#[async_trait]
impl ResearchRunStorePort for SqliteRuntimeStateStore {
    async fn start_research_run(&self, key: &ResearchRunKey, now: OffsetDateTime) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO research_runs
             (task_id, workspace_id, owner_id, session_id, turn_id, started_at, expires_at)
             VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT(task_id) DO NOTHING",
        )
        .bind(&key.task_id)
        .bind(&key.workspace_id)
        .bind(&key.owner_id)
        .bind(&key.session_id)
        .bind(&key.turn_id)
        .bind(now.unix_timestamp())
        .bind((now + Duration::minutes(RESEARCH_DURATION_MINUTES)).unix_timestamp())
        .execute(&mut *tx)
        .await?;
        load(&mut tx, key).await?.ok_or_else(unavailable)?;
        tx.commit().await?;
        Ok(())
    }

    async fn get_research_run(&self, key: &ResearchRunKey) -> Result<Option<ResearchRunUsage>> {
        let mut conn = self.read_pool.acquire().await?;
        load(&mut conn, key).await?.map(RunRow::usage).transpose()
    }

    async fn advance_research_model_step(
        &self,
        key: &ResearchRunKey,
        now: OffsetDateTime,
    ) -> Result<u32> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = load_active(&mut tx, key, now).await?;
        if row.model_steps_used >= RESEARCH_MAX_MODEL_STEPS {
            return Err(round_limit());
        }
        let steps = row.model_steps_used + 1;
        sqlx::query("UPDATE research_runs SET model_steps_used = ? WHERE task_id = ?")
            .bind(steps)
            .bind(&key.task_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(steps)
    }

    async fn reserve_research_run_call(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        kind: &ResearchRunCall,
        estimates: &[u32],
        now: OffsetDateTime,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut row = load_active(&mut tx, key, now).await?;
        let kind = match kind {
            ResearchRunCall::Search { query_count } => {
                if !(1..=RESEARCH_MAX_BATCH_ITEMS).contains(query_count)
                    || estimates.len() != *query_count
                    || row.rounds_used >= RESEARCH_MAX_ROUNDS
                {
                    return Err(round_limit());
                }
                row.rounds_used += 1;
                "search"
            }
            ResearchRunCall::Extract { urls } => {
                if row.rounds_used == 0
                    || row.last_extract_round == row.rounds_used
                    || !(1..=RESEARCH_MAX_BATCH_ITEMS).contains(&urls.len())
                    || estimates.len() != 1
                {
                    return Err(round_limit());
                }
                for url in urls {
                    let delivered: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM research_run_search_sources
                         WHERE task_id = ? AND url = ?)",
                    )
                    .bind(&key.task_id)
                    .bind(url)
                    .fetch_one(&mut *tx)
                    .await?;
                    if !delivered {
                        return Err(RetrievalError::new("research.source_out_of_scope").into());
                    }
                }
                row.last_extract_round = row.rounds_used;
                row.extractions_used += 1;
                "extract"
            }
            ResearchRunCall::Continue { snapshot_id } => {
                if row.extractions_used == 0
                    || row.pages_used >= RESEARCH_MAX_PAGES
                    || !estimates.is_empty()
                {
                    return Err(round_limit());
                }
                let issued: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM research_run_snapshots
                     WHERE task_id = ? AND snapshot_id = ?)",
                )
                .bind(&key.task_id)
                .bind(snapshot_id)
                .fetch_one(&mut *tx)
                .await?;
                if !issued {
                    return Err(RetrievalError::new("research.source_out_of_scope").into());
                }
                row.pages_used += 1;
                "continue"
            }
        };
        let units = estimates
            .iter()
            .try_fold(0u32, |sum, &units| sum.checked_add(units));
        let reserved = units
            .and_then(|units| units.checked_add(row.reserved_units))
            .filter(|reserved| *reserved <= RESEARCH_MAX_UNITS.saturating_sub(row.dispatched_units))
            .ok_or_else(|| RetrievalError::new("research.budget_exhausted"))?;
        let inserted = sqlx::query(
            "INSERT INTO research_run_calls (task_id, call_id, kind) VALUES (?, ?, ?)
             ON CONFLICT(task_id, call_id) DO NOTHING",
        )
        .bind(&key.task_id)
        .bind(call_id)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() == 0 {
            return Err(unavailable());
        }
        for (index, &units) in estimates
            .iter()
            .enumerate()
            .filter(|(_, units)| **units > 0)
        {
            sqlx::query(
                "INSERT INTO research_run_parts (task_id, call_id, part_index, units, state)
                 VALUES (?, ?, ?, ?, 'reserved')",
            )
            .bind(&key.task_id)
            .bind(call_id)
            .bind(index as u8)
            .bind(units)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE research_runs SET rounds_used = ?, last_extract_round = ?, extractions_used = ?,
             pages_used = ?, reserved_units = ? WHERE task_id = ?",
        )
        .bind(row.rounds_used)
        .bind(row.last_extract_round)
        .bind(row.extractions_used)
        .bind(row.pages_used)
        .bind(reserved)
        .bind(&key.task_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn commit_research_run_part(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        part_index: u8,
        check: &ResearchDispatchCheck<'_>,
    ) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = load_active(&mut tx, key, check()?).await?;
        let units: Option<u32> = sqlx::query_scalar(
            "UPDATE research_run_parts SET state = 'dispatched'
             WHERE task_id = ? AND call_id = ? AND part_index = ? AND state = 'reserved'
             RETURNING units",
        )
        .bind(&key.task_id)
        .bind(call_id)
        .bind(part_index)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(units) = units else { return Ok(false) };
        sqlx::query(
            "UPDATE research_runs SET reserved_units = MAX(reserved_units - ?, 0),
             dispatched_units = dispatched_units + ? WHERE task_id = ?",
        )
        .bind(units)
        .bind(units)
        .bind(&key.task_id)
        .execute(&mut *tx)
        .await?;
        row.ensure_active(check()?)?;
        tx.commit()
            .await
            .map_err(|_| RetrievalError::new("research.state_unavailable").with_dispatched(true))?;
        Ok(true)
    }

    async fn release_research_run_call(&self, key: &ResearchRunKey, call_id: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        load(&mut tx, key).await?.ok_or_else(unavailable)?;
        release_parts(&mut tx, &key.task_id, Some(call_id)).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn record_research_search_sources(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        urls: &[String],
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = load(&mut tx, key).await?.ok_or_else(unavailable)?;
        if row.ended_at.is_some() {
            return Err(unavailable());
        }
        let call: Option<String> = sqlx::query_scalar(
            "SELECT kind FROM research_run_calls WHERE task_id = ? AND call_id = ?",
        )
        .bind(&key.task_id)
        .bind(call_id)
        .fetch_optional(&mut *tx)
        .await?;
        if call.as_deref() != Some("search") {
            return Err(unavailable());
        }
        for url in urls {
            sqlx::query(
                "INSERT INTO research_run_search_sources (task_id, url) VALUES (?, ?)
                 ON CONFLICT(task_id, url) DO NOTHING",
            )
            .bind(&key.task_id)
            .bind(url)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn record_research_extract_snapshot(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        snapshot_id: &str,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        load(&mut tx, key).await?.ok_or_else(unavailable)?;
        sqlx::query(
            "INSERT INTO research_run_snapshots (task_id, call_id, snapshot_id)
             SELECT task_id, call_id, ? FROM research_run_calls
             WHERE task_id = ? AND call_id = ? AND kind = 'extract'
             ON CONFLICT(task_id, snapshot_id) DO NOTHING",
        )
        .bind(snapshot_id)
        .bind(&key.task_id)
        .bind(call_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn finish_research_run(&self, key: &ResearchRunKey, now: OffsetDateTime) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        load(&mut tx, key).await?.ok_or_else(unavailable)?;
        sqlx::query("UPDATE research_runs SET ended_at = ? WHERE task_id = ? AND ended_at IS NULL")
            .bind(now.unix_timestamp())
            .bind(&key.task_id)
            .execute(&mut *tx)
            .await?;
        release_parts(&mut tx, &key.task_id, None).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn stage_research_extract_sources(
        &self,
        key: &ResearchRunKey,
        call_id: &str,
        snapshot_id: &str,
        urls: &[String],
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        load(&mut tx, key).await?.ok_or_else(unavailable)?;
        for url in urls {
            let result = sqlx::query(
                "INSERT INTO research_run_extract_origins (task_id, call_id, snapshot_id, url)
                 SELECT c.task_id, c.call_id, ?, ? FROM research_run_calls c
                 JOIN research_run_parts p ON p.task_id = c.task_id AND p.call_id = c.call_id
                 WHERE c.task_id = ? AND c.call_id = ? AND c.kind = 'extract'
                 AND p.part_index = 0 AND p.state = 'dispatched'",
            )
            .bind(snapshot_id)
            .bind(url)
            .bind(&key.task_id)
            .bind(call_id)
            .execute(&mut *tx)
            .await?;
            if result.rows_affected() != 1 {
                return Err(unavailable());
            }
        }
        tx.commit().await?;
        Ok(())
    }

    async fn research_extract_origin(
        &self,
        key: &ResearchRunKey,
        snapshot_id: &str,
        url: &str,
    ) -> Result<Option<String>> {
        let mut conn = self.read_pool.acquire().await?;
        load(&mut conn, key).await?.ok_or_else(unavailable)?;
        Ok(sqlx::query_scalar(
            "SELECT o.call_id FROM research_run_extract_origins o
             JOIN research_run_snapshots s ON s.task_id = o.task_id
               AND s.snapshot_id = o.snapshot_id AND s.call_id = o.call_id
             WHERE o.task_id = ? AND o.snapshot_id = ? AND o.url = ?",
        )
        .bind(&key.task_id)
        .bind(snapshot_id)
        .bind(url)
        .fetch_optional(&mut *conn)
        .await?)
    }

    async fn index_research_evidence(
        &self,
        key: &ResearchRunKey,
        evidence: &ResearchEvidenceRef,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        load(&mut tx, key).await?.ok_or_else(unavailable)?;
        let result = sqlx::query(
            "INSERT INTO research_run_evidence (task_id, call_id, evidence_id, reference_json)
             SELECT c.task_id, c.call_id, ?, ? FROM research_run_calls c
             JOIN research_run_extract_origins o ON c.task_id = o.task_id
             JOIN research_run_snapshots s ON s.task_id = o.task_id
                AND s.snapshot_id = o.snapshot_id AND s.call_id = o.call_id
             WHERE c.task_id = ? AND c.call_id = ? AND c.kind IN ('extract', 'continue')
               AND o.snapshot_id = ? AND o.url = ? AND o.call_id = ?
               AND (SELECT COUNT(*) FROM research_run_evidence e WHERE e.task_id = c.task_id) < ?
             ON CONFLICT(task_id, evidence_id) DO NOTHING",
        )
        .bind(&evidence.evidence_id)
        .bind(serde_json::to_string(evidence)?)
        .bind(&key.task_id)
        .bind(&evidence.tool_call_id)
        .bind(&evidence.snapshot_id)
        .bind(&evidence.url)
        .bind(&evidence.fetch_origin)
        .bind(RESEARCH_MAX_EVIDENCE)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() == 0 {
            let existing: Option<String> = sqlx::query_scalar(
                "SELECT reference_json FROM research_run_evidence WHERE task_id = ? AND evidence_id = ?",
            )
            .bind(&key.task_id)
            .bind(&evidence.evidence_id)
            .fetch_optional(&mut *tx)
            .await?;
            if existing
                .as_deref()
                .map(serde_json::from_str::<ResearchEvidenceRef>)
                .transpose()?
                .as_ref()
                != Some(evidence)
            {
                return Err(unavailable());
            }
        }
        tx.commit().await?;
        Ok(())
    }

    async fn list_research_evidence(
        &self,
        key: &ResearchRunKey,
        now: OffsetDateTime,
    ) -> Result<Vec<ResearchEvidenceRef>> {
        let mut tx = self.read_pool.begin().await?;
        load_active(&mut tx, key, now).await?;
        let values: Vec<String> = sqlx::query_scalar(
            "SELECT reference_json FROM research_run_evidence WHERE task_id = ? ORDER BY evidence_id",
        )
        .bind(&key.task_id)
        .fetch_all(&mut *tx)
        .await?;
        values
            .into_iter()
            .map(|value| Ok(serde_json::from_str(&value)?))
            .collect()
    }

    async fn clean_research_evidence(&self, now: OffsetDateTime) -> Result<()> {
        let cutoff = (now - Duration::hours(24)).unix_timestamp();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for table in [
            "research_run_evidence",
            "research_run_extract_origins",
            "research_run_snapshots",
            "research_run_search_sources",
        ] {
            sqlx::query(&format!(
                "DELETE FROM {table} WHERE task_id IN (
                    SELECT task_id FROM research_runs WHERE COALESCE(ended_at, expires_at) <= ?
                )"
            ))
            .bind(cutoff)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn recover_research_runs(&self, now: OffsetDateTime) -> Result<()> {
        let cutoff = now.unix_timestamp();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        // Only expired (or already ended) runs are reconciled. A live run belongs to
        // some process that may still dispatch its reserved parts; releasing them
        // here would under-bill that run and could zero reservations it then commits.
        sqlx::query(
            "UPDATE research_run_parts SET state = 'released'
             WHERE state = 'reserved' AND task_id IN (
                 SELECT task_id FROM research_runs
                 WHERE COALESCE(ended_at, expires_at) <= ?
             )",
        )
        .bind(cutoff)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE research_runs SET reserved_units = 0
             WHERE reserved_units != 0 AND COALESCE(ended_at, expires_at) <= ?",
        )
        .bind(cutoff)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
