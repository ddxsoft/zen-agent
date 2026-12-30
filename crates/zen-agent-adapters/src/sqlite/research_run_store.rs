use anyhow::Result;
use async_trait::async_trait;
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{ResearchBudget, RetrievalError, SubagentResourceLimit, TaskEventKind};
use uuid::Uuid;
use zen_agent_ports::{
    ResearchDispatchCheck, ResearchEvidenceRef, ResearchRunCall, ResearchRunKey,
    ResearchRunStorePort, ResearchRunUsage, RESEARCH_DURATION_MINUTES, RESEARCH_MAX_BATCH_ITEMS,
    RESEARCH_MAX_EVIDENCE, RESEARCH_MAX_MODEL_STEPS, RESEARCH_MAX_PAGES, RESEARCH_MAX_ROUNDS,
    RESEARCH_MAX_UNITS,
};

use super::SqliteRuntimeStateStore;

pub(super) async fn apply_schema(pool: &SqlitePool) -> Result<()> {
    sqlx::Executor::execute(pool, sqlx::raw_sql(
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
    ))
    .await?;
    Ok(())
}

#[derive(FromRow)]
struct RunRow {
    root_task_id: Option<String>,
    credential_id: Option<String>,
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
            root_task_id:self.root_task_id,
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
        .fetch_optional(&mut *conn)
        .await?;
    if row.as_ref().is_some_and(|row| {
        row.workspace_id != key.workspace_id
            || row.owner_id != key.owner_id
            || row.session_id != key.session_id
            || row.turn_id != key.turn_id
            || row.credential_id != key.child_authority.as_ref().map(|a| a.credential_id.to_string())
    }) {
        return Err(RetrievalError::new("research.source_out_of_scope").into());
    }
    if let Some(authority) = &key.child_authority {
        let current: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tasks t JOIN subagent_runs r ON r.child_task_id=t.task_id
            WHERE t.task_id=? AND t.claimed_by=? AND t.lease_generation=? AND r.lease_generation=?)")
            .bind(&key.task_id).bind(authority.worker.to_string()).bind(authority.generation)
            .bind(authority.generation).fetch_one(&mut *conn).await?;
        if !current { return Err(unavailable()); }
    }
    if row.as_ref().is_some_and(|row| {
        row.credential_id.is_none() && row.root_task_id.as_deref().is_some_and(|root| root != key.task_id)
    }) && resume_binding(conn, key, None).await?.is_none() {
        return Err(unavailable());
    }
    Ok(row)
}

pub(super) async fn resume_binding(
    conn: &mut SqliteConnection,
    key: &ResearchRunKey,
    now_us: Option<i64>,
) -> Result<Option<(String, i64)>> {
    let Some(lease) = &key.resume_lease else { return Ok(None) };
    if key.child_authority.is_some()
        || key.task_id != lease.task_id.0.to_string()
        || key.turn_id != lease.turn_id.to_string()
        || key.session_id != lease.session_id.0.to_string()
        || key.owner_id != lease.owner_id.to_string()
    {
        return Ok(None);
    }
    sqlx::query_as(
        "SELECT r.root_task_id, r.deadline_us FROM authorized_research_roots r
         JOIN subagent_resume_requests q ON q.root_task_id = r.root_task_id AND q.session_id = r.session_id
         JOIN tasks t ON t.task_id = q.resume_task_id AND t.session_id = q.session_id
           AND t.resumed_from_task_id = r.root_task_id AND t.owner_id = r.owner_id
           AND t.workspace_id = r.workspace_id AND t.project_id IS r.project_id
           AND t.claimed_by = q.worker_id AND t.lease_generation = q.lease_generation
           AND t.lease_until_us = q.lease_until_us
         WHERE q.resume_id = ?1 AND q.root_task_id = ?2 AND t.task_id = ?3 AND t.turn_id = ?4
           AND t.session_id = ?5 AND t.owner_id = ?6 AND t.workspace_id = ?7
           AND q.worker_id = ?8 AND q.lease_generation = ?9
           AND (?10 IS NULL OR q.lease_until_us > ?10 AND r.deadline_us > ?10)
           AND q.state = 'STARTED' AND r.state = 'MERGING' AND r.merge_task_id = t.task_id
           AND t.lifecycle_state IN ('QUEUED','PLANNED','EXECUTING','WAITING_TOOL')
           AND t.delegation_stopped_at_us IS NULL",
    )
    .bind(lease.resume_id.to_string())
    .bind(lease.root_task_id.0.to_string())
    .bind(&key.task_id)
    .bind(&key.turn_id)
    .bind(&key.session_id)
    .bind(&key.owner_id)
    .bind(&key.workspace_id)
    .bind(lease.worker.to_string())
    .bind(lease.generation)
    .bind(now_us)
    .fetch_optional(conn)
    .await
    .map_err(Into::into)
}

async fn load_active(
    conn: &mut SqliteConnection,
    key: &ResearchRunKey,
    now: OffsetDateTime,
) -> Result<RunRow> {
    let row = load(conn, key).await?.ok_or_else(unavailable)?;
    row.ensure_active(now)?;
    if let Some(root) = &row.root_task_id {
        let permitted = root_binding(conn, key, now).await?;
        if permitted.as_ref().map(|(id, _, _)| id) != Some(root) {
            return Err(unavailable());
        }
    }
    Ok(row)
}

/// The durable root is derived from the actual task/lease, not supplied by
/// a model or selected skill. A known research task without authority fails.
async fn root_binding(
    conn: &mut SqliteConnection, key: &ResearchRunKey, now: OffsetDateTime,
) -> Result<Option<(String, Option<String>, i64)>> {
    let now_us = super::subagent_plan_store::epoch_us(now);
    if key.resume_lease.is_some() {
        return resume_binding(conn, key, Some(now_us)).await?
            .map(|(root, deadline)| Some((root, None, deadline))).ok_or_else(unavailable);
    }
    if let Some(a) = &key.child_authority {
        let id = a.credential_id.to_string();
        let row: Option<(String,i64)> = sqlx::query_as("SELECT r.root_task_id,c.deadline_us
            FROM authorized_research_children c JOIN subagent_runs r ON r.child_task_id=c.child_task_id
            JOIN tasks t ON t.task_id=r.child_task_id
            WHERE c.credential_id=?1 AND r.child_task_id=?2 AND r.child_session_id=?3
            AND r.owner_id=?4 AND r.workspace_id=?5 AND t.turn_id=?6
            AND t.claimed_by=?7 AND t.lease_generation=?8 AND r.lease_generation=?8
            AND c.deadline_us>?9 AND t.lease_until_us>?9
            AND t.lifecycle_state='EXECUTING' AND t.delegation_stopped_at_us IS NULL AND r.state='RUNNING'")
            .bind(&id).bind(&key.task_id).bind(&key.session_id).bind(&key.owner_id)
            .bind(&key.workspace_id).bind(&key.turn_id).bind(a.worker.to_string()).bind(a.generation)
            .bind(now_us).fetch_optional(&mut *conn).await?;
        return row.map(|(root, deadline)| Some((root, Some(id), deadline))).ok_or_else(unavailable);
    }
    let research: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tasks t
          WHERE t.task_id=? AND (t.subagent_preset='web_research' OR t.resumed_from_task_id IS NOT NULL))
          OR EXISTS(SELECT 1 FROM subagent_runs WHERE child_task_id=? AND preset='web_research')")
        .bind(&key.task_id).bind(&key.task_id).fetch_one(&mut *conn).await?;
    if !research { return Ok(None); }
    let row: Option<(String,i64)> = sqlx::query_as("SELECT r.root_task_id,r.deadline_us
        FROM authorized_research_roots r JOIN tasks t ON t.task_id=?1
        WHERE t.task_id=r.root_task_id AND (r.state IN ('OPEN','SEALED') OR r.merge_task_id=t.task_id)
        AND t.session_id=r.session_id AND t.owner_id=r.owner_id AND t.project_id IS r.project_id
        AND t.workspace_id=r.workspace_id AND t.session_id=?2 AND t.owner_id=?3 AND t.workspace_id=?4
        AND t.turn_id=?5 AND r.deadline_us>?6 AND t.delegation_stopped_at_us IS NULL
        AND t.lifecycle_state IN ('QUEUED','PLANNED','EXECUTING','WAITING_TOOL','WAITING_APPROVAL')")
        .bind(&key.task_id).bind(&key.session_id).bind(&key.owner_id).bind(&key.workspace_id)
        .bind(&key.turn_id).bind(now_us).fetch_optional(&mut *conn).await?;
    row.map(|(root, deadline)|Some((root,None,deadline))).ok_or_else(unavailable)
}

fn share<'a>(row: &RunRow, key: &'a ResearchRunKey) -> Option<&'a str> {
    row.credential_id.as_ref().map(|_| key.task_id.as_str())
}

async fn charge_shared(conn: &mut SqliteConnection, row: &RunRow, key: &ResearchRunKey,
    dimension: &str, amount: i64, now: OffsetDateTime) -> Result<()> {
    let Some(root) = &row.root_task_id else { return Ok(()) };
    let changed=sqlx::query("UPDATE subagent_budget_reservations SET consumed=consumed+?1,updated_at=?2
       WHERE root_task_id=?3 AND child_task_id IS ?4 AND dimension=?5 AND state='RESERVED'
       AND consumed+?1<=reserved")
        .bind(amount).bind(super::session_store::format_timestamp(now)?).bind(root)
        .bind(share(row,key)).bind(dimension).execute(conn).await?.rows_affected();
    if changed != 1 { return Err(RetrievalError::new("research.budget_exhausted").into()); }
    Ok(())
}

async fn shared_capacity(conn: &mut SqliteConnection, row: &RunRow, key: &ResearchRunKey,
    dimension: &str) -> Result<(i64,i64)> {
    sqlx::query_as("SELECT reserved,consumed FROM subagent_budget_reservations
        WHERE root_task_id=? AND child_task_id IS ? AND dimension=? AND state='RESERVED'")
        .bind(&row.root_task_id).bind(share(row,key)).bind(dimension)
        .fetch_optional(conn).await?.ok_or_else(unavailable)
}

pub(super) async fn release_parts(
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
        let binding=root_binding(&mut tx,key,now).await?;
        if key.resume_lease.is_some() {
            sqlx::query("UPDATE tasks SET lifecycle_state='EXECUTING',updated_at=?
                WHERE task_id=? AND lifecycle_state='QUEUED'")
                .bind(super::session_store::format_timestamp(now)?)
                .bind(&key.task_id).execute(&mut *tx).await?;
        }
        let expires_at = (now + Duration::minutes(RESEARCH_DURATION_MINUTES)).unix_timestamp();
        sqlx::query(
            "INSERT INTO research_runs
             (task_id, workspace_id, owner_id, session_id, turn_id, started_at, expires_at, root_task_id, parent_task_id, credential_id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(task_id) DO NOTHING",
        )
        .bind(&key.task_id)
        .bind(&key.workspace_id)
        .bind(&key.owner_id)
        .bind(&key.session_id)
        .bind(&key.turn_id)
        .bind(now.unix_timestamp())
        .bind(binding.as_ref().map_or(expires_at, |(_,_,deadline)| expires_at.min(deadline/1_000_000)))
        .bind(binding.as_ref().map(|(root,_,_)|root))
        .bind(binding.as_ref().and_then(|(root,credential,_)|credential.as_ref().map(|_|root)))
        .bind(binding.as_ref().and_then(|(_,credential,_)|credential.as_ref()))
        .execute(&mut *tx)
        .await?;
        let row=load(&mut tx, key).await?.ok_or_else(unavailable)?;
        if row.root_task_id.as_ref()!=binding.as_ref().map(|(root,_,_)|root) { return Err(unavailable()); }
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
        if row.root_task_id.is_some() {
            if row.credential_id.is_some() { return Err(unavailable()); }
            let (cap,used)=shared_capacity(&mut tx,&row,key,"model_steps").await?;
            if used>=cap { return Err(round_limit()); }
            tx.commit().await?;
            return Ok((used+1).try_into()?);
        }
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

    async fn commit_parent_research_attempt(
        &self, key: &ResearchRunKey, attempt_id: &str, now: OffsetDateTime,
        policy_digest: &str, scope: &zen_agent_domain::DelegatedResearchScope,
        requested: SubagentResourceLimit,
    ) -> Result<Option<SubagentResourceLimit>> {
        let mut tx=self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row=load_active(&mut tx,key,now).await?;
        let Some(root)=&row.root_task_id else { return Ok(None) };
        if row.credential_id.is_some() || attempt_id.is_empty() || attempt_id.len()>256 { return Err(unavailable()); }
        // Check the approved binding in the same transaction as the charge.
        // This applies to the original parent and to every resumed attempt.
        let matches: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM authorized_research_roots
             WHERE root_task_id=? AND policy_digest=? AND web_config_digest=? AND research_digest=?)",
        ).bind(root).bind(policy_digest).bind(&scope.web_config_digest)
            .bind(&scope.research_digest).fetch_one(&mut *tx).await?;
        anyhow::ensure!(matches, "subagent.research_scope_changed");
        let id=Uuid::new_v5(&Uuid::parse_str(root)?,format!("research-parent:{}:{}",key.task_id,attempt_id).as_bytes());
        let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task_events WHERE event_id=?)")
            .bind(id.to_string()).fetch_one(&mut *tx).await?;
        if exists { return Err(unavailable()); }
        let (input,_)=shared_capacity(&mut tx,&row,key,"input_tokens").await?;
        let (output,_)=shared_capacity(&mut tx,&row,key,"output_tokens").await?;
        let input=input/i64::from(ResearchBudget::PARENT.model_steps);
        let output=output/i64::from(ResearchBudget::PARENT.model_steps);
        if input<=0 || output<=0 { return Err(unavailable()); }
        let bound=SubagentResourceLimit{model_steps:1,input_tokens:input.try_into()?,output_tokens:output.try_into()?};
        anyhow::ensure!(
            requested.model_steps == 1 && requested.input_tokens <= bound.input_tokens
                && requested.output_tokens <= bound.output_tokens,
            "subagent.model_input_limit"
        );
        for (dim,units) in [("model_steps",1),("input_tokens",input),("output_tokens",output)] {
            charge_shared(&mut tx,&row,key,dim,units,now).await?;
        }
        sqlx::query("UPDATE research_runs SET model_steps_used=model_steps_used+1 WHERE task_id=?")
            .bind(&key.task_id).execute(&mut *tx).await?;
        super::subagent_plan_store::append_event(&mut tx,&key.task_id,id,TaskEventKind::SubagentDispatchCommitted,
            serde_json::json!({"attempt_id":attempt_id,"resources":bound}),&super::session_store::format_timestamp(now)?).await?;
        tx.commit().await?;
        Ok(Some(bound))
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
        if row.root_task_id.is_some() {
            let (cap,used)=shared_capacity(&mut tx,&row,key,"web_units").await?;
            let outstanding:i64=sqlx::query_scalar("SELECT COALESCE(SUM(p.units),0) FROM research_run_parts p
                JOIN research_runs r ON r.task_id=p.task_id WHERE r.root_task_id=? AND r.credential_id IS ? AND p.state='reserved'")
                .bind(&row.root_task_id).bind(&row.credential_id).fetch_one(&mut *tx).await?;
            if used+outstanding+i64::from(units.ok_or_else(unavailable)?)>cap {
                return Err(RetrievalError::new("research.budget_exhausted").into());
            }
            let dimension=match kind {"search"=>"search_batches","extract"=>"extract_batches",_=>"continuations"};
            charge_shared(&mut tx,&row,key,dimension,1,now).await?;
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
        let now=check()?;
        charge_shared(&mut tx,&row,key,"web_units",i64::from(units),now).await?;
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
        if key.resume_lease.is_some() {
            root_binding(&mut tx, key, now).await?;
        }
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
        let now_us = super::subagent_plan_store::epoch_us(now);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "DELETE FROM research_parent_evidence WHERE root_task_id IN (
                SELECT root_task_id FROM delegation_roots WHERE deadline_us <= ? OR state = 'CLOSED'
            )",
        )
        .bind(now_us)
        .execute(&mut *tx)
        .await?;
        for table in [
            "research_run_evidence",
            "research_run_extract_origins",
            "research_run_snapshots",
            "research_run_search_sources",
        ] {
            sqlx::query(&format!(
                "DELETE FROM {table} WHERE task_id IN (
                    SELECT run.task_id FROM research_runs run WHERE COALESCE(run.ended_at, run.expires_at) <= ?
                      AND NOT EXISTS (SELECT 1 FROM delegation_roots r WHERE r.root_task_id = run.root_task_id
                         AND r.state IN ('OPEN', 'SEALED', 'MERGING') AND r.deadline_us > ?)
                )"
            ))
            .bind(cutoff)
            .bind(now_us)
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
