use anyhow::{ensure, Result};
use async_trait::async_trait;
use serde_json::json;
use sqlx::{Row, SqliteConnection};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    domain_digest, SessionId, SubagentPreset, SubagentResourceLimit, SubagentResult, SubagentState,
    TaskEventKind, TaskId,
};
use zen_agent_ports::{
    ChildLease, ChildTerminal, ClaimChild, DelegationParent, DispatchCommit, DispatchIntent,
    SubagentChange, SubagentList, SubagentResultPage, SubagentRunStorePort, SubagentSnapshot,
};

use super::{
    session_store::format_timestamp,
    subagent_plan_store::{append_event, decide, dimensions, epoch_us, notify_parent},
    SqliteRuntimeStateStore,
};

const LIVE_LEASE: &str =
    "SELECT EXISTS (SELECT 1 FROM tasks t JOIN subagent_runs r ON r.child_task_id = t.task_id
      JOIN active_subagent_parents p ON p.task_id = r.parent_task_id AND p.owner_id = r.owner_id
        AND p.project_id IS r.project_id AND p.workspace_id = r.workspace_id
      JOIN sessions s ON s.session_id = r.child_session_id AND s.governance_stop_required = 0
      WHERE t.task_id = ?1 AND t.claimed_by = ?2 AND t.lease_generation = ?3
        AND r.lease_generation = ?3 AND t.lease_until_us > ?4 AND r.deadline_us > ?4
        AND t.delegation_stopped_at_us IS NULL AND t.lifecycle_state IN ('EXECUTING','WAITING_TOOL')
        AND r.state = 'RUNNING' AND r.preset = 'readonly')";

async fn live(db: &mut SqliteConnection, lease: &ChildLease, now_us: i64) -> Result<bool> {
    Ok(sqlx::query_scalar(LIVE_LEASE)
        .bind(lease.child_id.0.to_string())
        .bind(lease.worker.to_string())
        .bind(lease.generation)
        .bind(now_us)
        .fetch_one(db)
        .await?)
}

#[async_trait]
impl SubagentRunStorePort for SqliteRuntimeStateStore {
    async fn list_subagents(&self, parent: &DelegationParent) -> Result<SubagentList> {
        let mut tx = self.read_pool.begin().await?;
        authorize_parent(&mut tx, parent).await?;
        let parent_id = parent.task_id.0.to_string();
        let children = sqlx::query(&format!(
            "SELECT r.child_task_id, r.state, r.state_reason, r.result_ref FROM {SCOPED_RUNS}
             ORDER BY r.created_at, r.child_task_id"
        ))
        .bind(&parent_id)
        .fetch_all(&mut *tx)
        .await?;
        let (used_slots, next_cursor): (u32, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM delegated_task_plans
                      WHERE parent_task_id = ?1 AND request_key IS NOT NULL),
                    COALESCE(MAX(sequence_no), 0) FROM task_events WHERE task_id = ?1",
        )
        .bind(&parent_id)
        .fetch_one(&mut *tx)
        .await?;
        let children = children
            .into_iter()
            .map(|row| {
                Ok(SubagentSnapshot {
                    child_id: TaskId(Uuid::parse_str(row.get("child_task_id"))?),
                    state: parse_state(row.get("state"))?,
                    reason_code: row.get("state_reason"),
                    result_available: row.get::<Option<String>, _>("result_ref").is_some(),
                })
            })
            .collect::<Result<_>>()?;
        tx.commit().await?;
        Ok(SubagentList {
            children,
            used_slots,
            next_cursor,
        })
    }

    async fn wait_subagents(
        &self,
        parent: &DelegationParent,
        children: &[TaskId],
        after: i64,
        hold: std::time::Duration,
    ) -> Result<Vec<SubagentChange>> {
        ensure!(
            after >= 0 && children.len() <= 4 && hold.as_millis() <= 120_000,
            "subagent.invalid_wait"
        );
        let mut notices = self.subscribe_runtime_events();
        let deadline = tokio::time::Instant::now() + hold;
        let parent_id = parent.task_id.0.to_string();
        loop {
            let mut tx = self.read_pool.begin().await?;
            authorize_parent(&mut tx, parent).await?;
            for child in children {
                ensure_child(&mut tx, &parent_id, child).await?;
            }
            let rows = sqlx::query(&format!(
                "SELECT e.sequence_no, e.payload_json, result.result_ref, result.summary, result.summary_digest
                 FROM task_events e LEFT JOIN subagent_results result
                   ON result.parent_task_id = e.task_id
                   AND result.child_task_id = json_extract(e.payload_json, '$.child_id')
                   AND json_extract(e.payload_json, '$.state') = 'COMPLETED'
                 WHERE e.task_id = ?1 AND e.sequence_no > ?2 AND e.event_kind = 'subagent.state_changed'
                 AND json_extract(e.payload_json, '$.child_id') IN (SELECT r.child_task_id FROM {SCOPED_RUNS})
                 ORDER BY e.sequence_no"
            )).bind(&parent_id).bind(after).fetch_all(&mut *tx).await?;
            tx.commit().await?;
            let mut changes = Vec::new();
            for row in rows {
                let mut payload: serde_json::Value = serde_json::from_str(row.get("payload_json"))?;
                payload["cursor"] = json!(row.get::<i64, _>("sequence_no"));
                let mut change: SubagentChange = serde_json::from_value(payload)?;
                if children.is_empty() || children.contains(&change.child_id) {
                    if let Some(summary) = row.get::<Option<String>, _>("summary") {
                        let digest: &str = row.get("summary_digest");
                        ensure!(
                            domain_digest("subagent-summary", summary.as_bytes())?.as_str()
                                == digest,
                            "subagent.invalid_result"
                        );
                        change.untrusted_summary = Some(summary);
                        change.result_ref = row.get("result_ref");
                    }
                    changes.push(change);
                }
            }
            if !changes.is_empty() || tokio::time::Instant::now() >= deadline {
                return Ok(changes);
            }
            let pause =
                (tokio::time::Instant::now() + std::time::Duration::from_secs(1)).min(deadline);
            let _ = tokio::time::timeout_at(pause, notices.recv()).await;
        }
    }

    async fn read_subagent_result(
        &self,
        parent: &DelegationParent,
        child: &TaskId,
        offset: usize,
        limit: usize,
    ) -> Result<SubagentResultPage> {
        ensure!(
            (1..=65_536).contains(&limit),
            "subagent.invalid_result_range"
        );
        let mut tx = self.read_pool.begin().await?;
        authorize_parent(&mut tx, parent).await?;
        let parent_id = parent.task_id.0.to_string();
        ensure_child(&mut tx, &parent_id, child).await?;
        let row = sqlx::query(
            "SELECT s.* FROM subagent_results s JOIN subagent_runs r
                ON s.child_task_id = r.child_task_id AND s.result_ref = r.result_ref
             WHERE s.parent_task_id = ? AND s.child_task_id = ? AND r.state = 'COMPLETED'",
        )
        .bind(&parent_id)
        .bind(child.0.to_string())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| anyhow::anyhow!("subagent.result_unavailable"))?;
        tx.commit().await?;
        let encoded: &str = row.get("body_json");
        let summary: String = row.get("summary");
        let body_digest: String = row.get("body_digest");
        ensure!(
            encoded.len() <= 65_536
                && i64::try_from(encoded.len())? == row.get::<i64, _>("body_bytes")
                && domain_digest("subagent-body", encoded.as_bytes())?.as_str() == body_digest
                && domain_digest("subagent-summary", summary.as_bytes())?.as_str()
                    == row.get::<&str, _>("summary_digest"),
            "subagent.invalid_result"
        );
        let body: String = serde_json::from_str(encoded)?;
        let mut start = offset.min(body.len());
        while !body.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = start.saturating_add(limit).min(body.len());
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        ensure!(
            end > start || start == body.len(),
            "subagent.invalid_result_range"
        );
        Ok(SubagentResultPage {
            result: SubagentResult {
                child_id: child.clone(),
                preset: SubagentPreset::Readonly,
                state: SubagentState::Completed,
                summary,
                body_digest,
                sources: serde_json::from_str(row.get("sources_json"))?,
                gaps: serde_json::from_str(row.get("gaps_json"))?,
            },
            body: body[start..end].to_owned(),
            offset: start,
            next_offset: (end < body.len()).then_some(end),
        })
    }

    async fn cancel_subagent(
        &self,
        parent: &DelegationParent,
        child: &TaskId,
        now: OffsetDateTime,
    ) -> Result<SubagentState> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        authorize_parent(&mut tx, parent).await?;
        let parent_id = parent.task_id.0.to_string();
        let child_id = child.0.to_string();
        let row = ensure_child(&mut tx, &parent_id, child).await?;
        let current = parse_state(row.get("state"))?;
        let generation = row.get("lease_generation");
        let at = format_timestamp(now)?;
        let reason = Some("subagent.cancel_requested");
        let state = match current {
            SubagentState::Queued => {
                settle(
                    &mut tx,
                    &child_id,
                    &parent_id,
                    generation,
                    SubagentState::Canceled,
                    reason,
                    &at,
                )
                .await?;
                SubagentState::Canceled
            }
            SubagentState::Running => {
                set_state(
                    &mut tx,
                    &child_id,
                    &parent_id,
                    generation,
                    SubagentState::Cancelling,
                    reason,
                    &at,
                )
                .await?;
                SubagentState::Cancelling
            }
            state => state,
        };
        tx.commit().await?;
        if state != current {
            notify_parent(self, parent.task_id.clone()).await;
        }
        Ok(state)
    }

    async fn claim_child(&self, request: ClaimChild) -> Result<Option<ChildLease>> {
        ensure!(
            (1..=2).contains(&request.max_running) && (1..=30).contains(&request.lease_secs),
            "subagent.invalid_limit"
        );
        let now_us = epoch_us(request.now);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT r.*, t.lease_generation AS prior_generation, t.turn_id, e.scope_json,
                    (SELECT reserved FROM subagent_budget_reservations WHERE child_task_id = t.task_id
                        AND dimension = 'model_steps' AND state = 'RESERVED') AS model_steps,
                    (SELECT reserved FROM subagent_budget_reservations WHERE child_task_id = t.task_id
                        AND dimension = 'input_tokens' AND state = 'RESERVED') AS input_tokens,
                    (SELECT reserved FROM subagent_budget_reservations WHERE child_task_id = t.task_id
                        AND dimension = 'output_tokens' AND state = 'RESERVED') AS output_tokens
               FROM subagent_runs r
               JOIN tasks t ON t.task_id = r.child_task_id
               JOIN task_graph_edges e ON e.child_task_id = t.task_id AND e.parent_task_id = r.parent_task_id
               JOIN active_subagent_parents p ON p.task_id = r.parent_task_id AND p.owner_id = r.owner_id
                 AND p.project_id IS r.project_id AND p.workspace_id = r.workspace_id
               JOIN delegated_task_plans d ON d.child_task_id = t.task_id AND d.state = 'approved'
                 AND d.request_key = r.request_key AND d.parent_task_id = r.parent_task_id
               JOIN sessions s ON s.session_id = r.child_session_id AND s.governance_stop_required = 0
                 AND s.session_kind = 'subagent'
              WHERE r.state = 'QUEUED' AND r.preset = 'readonly' AND r.deadline_us > ?1
                AND t.lifecycle_state = 'QUEUED' AND t.claimed_by IS NULL AND t.attempt_count < 2
                AND t.delegation_stopped_at_us IS NULL
                AND (SELECT COUNT(*) FROM subagent_runs sibling
                     JOIN tasks slot ON slot.task_id = sibling.child_task_id
                     WHERE sibling.parent_task_id = r.parent_task_id
                      AND sibling.state IN ('RUNNING','CANCELLING') AND slot.lease_until_us > ?1) < ?2
              ORDER BY r.created_at, r.child_task_id LIMIT 1",
        ).bind(now_us).bind(request.max_running).fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(None);
        };
        let child_id: &str = row.get("child_task_id");
        let parent_id: &str = row.get("parent_task_id");
        let prior = row.get::<i64, _>("prior_generation");
        let generation = prior + 1;
        let deadline_us: i64 = row.get("deadline_us");
        let lease_until_us = deadline_us.min(now_us + i64::from(request.lease_secs) * 1_000_000);
        let limit = SubagentResourceLimit {
            model_steps: row.try_get::<i64, _>("model_steps")?.try_into()?,
            input_tokens: row.try_get::<i64, _>("input_tokens")?.try_into()?,
            output_tokens: row.try_get::<i64, _>("output_tokens")?.try_into()?,
        };
        ensure!(
            dimensions(limit).into_iter().all(|(_, value)| value > 0),
            "subagent.invalid_reservation"
        );
        let at = format_timestamp(request.now)?;
        let changed = sqlx::query(
            "UPDATE tasks SET claimed_by = ?, lease_generation = ?, lease_until_us = ?,
             attempt_count = attempt_count + 1, lifecycle_state = 'EXECUTING', updated_at = ?
             WHERE task_id = ? AND lease_generation = ? AND lifecycle_state = 'QUEUED'",
        )
        .bind(request.worker.to_string())
        .bind(generation)
        .bind(lease_until_us)
        .bind(&at)
        .bind(child_id)
        .bind(prior)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        ensure!(changed == 1, "subagent.stale_lease");
        set_state(
            &mut tx,
            child_id,
            parent_id,
            generation,
            SubagentState::Running,
            None,
            &at,
        )
        .await?;
        let lease = ChildLease {
            worker: request.worker,
            generation,
            lease_until_us,
            deadline_us,
            limit,
            child_id: TaskId(Uuid::parse_str(child_id)?),
            parent_id: TaskId(Uuid::parse_str(parent_id)?),
            session_id: SessionId(Uuid::parse_str(row.get("child_session_id"))?),
            turn_id: Uuid::parse_str(row.get("turn_id"))?,
            owner_id: Uuid::parse_str(row.get("owner_id"))?,
            project_id: row.get("project_id"),
            scope: serde_json::from_str(row.get("scope_json"))?,
            model_route_json: row.get("model_route_json"),
            policy_digest: row.get("policy_digest"),
        };
        tx.commit().await?;
        notify_parent(self, lease.parent_id.clone()).await;
        Ok(Some(lease))
    }

    async fn renew_child(
        &self,
        lease: &ChildLease,
        now: OffsetDateTime,
        lease_secs: u32,
    ) -> Result<bool> {
        ensure!((1..=30).contains(&lease_secs), "subagent.invalid_limit");
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let now_us = epoch_us(now);
        let active = live(&mut tx, lease, now_us).await?;
        if active {
            sqlx::query("UPDATE tasks SET lease_until_us = MIN(?1,
                (SELECT deadline_us FROM subagent_runs WHERE child_task_id = ?2)) WHERE task_id = ?2")
                .bind(now_us + i64::from(lease_secs) * 1_000_000)
                .bind(lease.child_id.0.to_string()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(active)
    }

    async fn child_can_dispatch(&self, lease: &ChildLease, now: OffsetDateTime) -> Result<bool> {
        let mut db = self.read_pool.acquire().await?;
        live(&mut db, lease, epoch_us(now)).await
    }

    async fn commit_dispatch(&self, intent: DispatchIntent) -> Result<DispatchCommit> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        ensure!(
            live(&mut tx, &intent.lease, epoch_us(intent.now)).await?,
            "subagent.stale_lease"
        );
        ensure!(
            intent.step > 0
                && intent.step <= intent.lease.limit.model_steps
                && intent.resources.model_steps == 1
                && intent.resources.input_tokens > 0
                && intent.resources.output_tokens > 0,
            "subagent.invalid_dispatch"
        );
        let child = intent.lease.child_id.0;
        let child_id = child.to_string();
        let id = Uuid::new_v5(
            &child,
            format!("dispatch:{}:{}", intent.lease.generation, intent.step).as_bytes(),
        );
        let recorded: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task_events WHERE event_id = ?)")
                .bind(id.to_string())
                .fetch_one(&mut *tx)
                .await?;
        if recorded {
            tx.commit().await?;
            return Ok(DispatchCommit::AlreadyCommitted);
        }
        let at = format_timestamp(intent.now)?;
        for (dimension, amount) in dimensions(intent.resources) {
            let changed = sqlx::query(
                "UPDATE subagent_budget_reservations SET consumed = consumed + ?1, updated_at = ?2
                 WHERE child_task_id = ?3 AND dimension = ?4 AND state = 'RESERVED'
                   AND reserved - consumed >= ?1",
            )
            .bind(i64::try_from(amount)?)
            .bind(&at)
            .bind(&child_id)
            .bind(dimension)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            ensure!(changed == 1, "subagent.budget_exceeded");
        }
        append_event(&mut tx, &child_id, id, TaskEventKind::SubagentDispatchCommitted,
            json!({ "step": intent.step, "generation": intent.lease.generation, "resources": intent.resources }), &at).await?;
        tx.commit().await?;
        Ok(DispatchCommit::Granted)
    }

    async fn finish_child(
        &self,
        lease: &ChildLease,
        terminal: ChildTerminal,
        now: OffsetDateTime,
    ) -> Result<SubagentState> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let child = lease.child_id.0.to_string();
        let parent = lease.parent_id.0.to_string();
        let row = sqlx::query(
            "SELECT r.state, t.claimed_by, t.lease_generation
             FROM subagent_runs r JOIN tasks t ON t.task_id = r.child_task_id
             WHERE r.child_task_id = ? AND r.parent_task_id = ?",
        )
        .bind(&child)
        .bind(&parent)
        .fetch_one(&mut *tx)
        .await?;
        ensure!(
            lease.generation == row.get::<i64, _>("lease_generation")
                && row.get::<Option<String>, _>("claimed_by").as_deref()
                    == Some(lease.worker.to_string().as_str()),
            "subagent.stale_lease"
        );
        let current = parse_state(row.get("state"))?;
        if matches!(
            current,
            SubagentState::Completed
                | SubagentState::Failed
                | SubagentState::Canceled
                | SubagentState::Unknown
        ) {
            tx.commit().await?;
            return Ok(current);
        }
        let at = format_timestamp(now)?;
        let (state, reason) = match terminal {
            ChildTerminal::Canceled if current == SubagentState::Cancelling => {
                (SubagentState::Canceled, Some("subagent.canceled"))
            }
            terminal => {
                ensure!(
                    live(&mut tx, lease, epoch_us(now)).await?,
                    "subagent.stale_lease"
                );
                match terminal {
                    ChildTerminal::Completed {
                        summary,
                        body,
                        sources,
                        gaps,
                    } => {
                        let body_json = serde_json::to_string(&body)?;
                        ensure!(
                            summary.len() <= 4096
                                && body_json.len() <= 65536
                                && sources.len() <= 32
                                && gaps.len() <= 128
                                && sources.iter().chain(&gaps).all(|value| value.len() <= 1024),
                            "subagent.invalid_result"
                        );
                        let result_ref = format!("subagent:{}", lease.child_id.0);
                        sqlx::query(
                            "INSERT INTO subagent_results (child_task_id, parent_task_id, summary, summary_digest,
                             body_json, body_bytes, body_digest, result_ref, sources_json, gaps_json, created_at)
                             VALUES (?,?,?,?,?,?,?,?,?,?,?)",
                        ).bind(&child).bind(&parent)
                            .bind(&summary).bind(domain_digest("subagent-summary", summary.as_bytes())?.as_str())
                            .bind(&body_json).bind(i64::try_from(body_json.len())?)
                            .bind(domain_digest("subagent-body", body_json.as_bytes())?.as_str())
                            .bind(&result_ref).bind(serde_json::to_string(&sources)?)
                            .bind(serde_json::to_string(&gaps)?).bind(&at).execute(&mut *tx).await?;
                        sqlx::query(
                            "UPDATE subagent_runs SET result_ref = ? WHERE child_task_id = ?",
                        )
                        .bind(&result_ref)
                        .bind(&child)
                        .execute(&mut *tx)
                        .await?;
                        (SubagentState::Completed, None)
                    }
                    ChildTerminal::Failed => {
                        (SubagentState::Failed, Some("subagent.execution_failed"))
                    }
                    ChildTerminal::Canceled => (SubagentState::Canceled, Some("subagent.canceled")),
                }
            }
        };
        settle(
            &mut tx,
            &child,
            &parent,
            lease.generation,
            state,
            reason,
            &at,
        )
        .await?;
        tx.commit().await?;
        notify_parent(self, lease.parent_id.clone()).await;
        Ok(state)
    }

    async fn reconcile_children(
        &self,
        now: OffsetDateTime,
        enabled: bool,
        startup: bool,
    ) -> Result<()> {
        reconcile(self, now, enabled, startup).await
    }
}

// Parent-task reads can outlive the foreground turn, but never the current ownership
// or project authorization. The edge is required even when the child ID is known.
const SCOPED_RUNS: &str = "subagent_runs r
    JOIN tasks p ON p.task_id = r.parent_task_id AND p.session_id = r.parent_session_id
        AND p.owner_id = r.owner_id AND p.workspace_id = r.workspace_id AND p.project_id IS r.project_id
    JOIN task_graph_edges edge ON edge.parent_task_id = p.task_id AND edge.child_task_id = r.child_task_id
        AND edge.relationship_kind = 'delegated_subtask'
    WHERE r.parent_task_id = ?1 AND r.preset = 'readonly'";

async fn authorize_parent(db: &mut SqliteConnection, parent: &DelegationParent) -> Result<()> {
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tasks t JOIN sessions s ON s.session_id = t.session_id
            WHERE t.task_id = ? AND t.session_id = ? AND t.turn_id = ? AND s.owner_id = ?
              AND t.owner_id = s.owner_id AND t.project_id IS s.project_id AND t.workspace_id = s.workspace_id
              AND t.subagent_preset = 'readonly' AND s.session_kind = 'user' AND s.governance_stop_required = 0
              AND (s.owner_id = '00000000-0000-0000-0000-000000000000' OR (
                EXISTS (SELECT 1 FROM team_users u WHERE u.user_id = s.owner_id AND u.enabled = 1)
                AND (s.project_id IS NULL OR EXISTS (
                    SELECT 1 FROM team_projects p JOIN team_project_members m USING(project_id)
                    WHERE p.project_id = s.project_id AND m.user_id = s.owner_id AND p.enabled = 1
                ))
              )))",
    ).bind(parent.task_id.0.to_string()).bind(parent.session_id.0.to_string())
     .bind(parent.turn_id.to_string()).bind(parent.owner_id.to_string()).fetch_one(db).await?;
    ensure!(allowed, "subagent.not_found_or_forbidden");
    Ok(())
}

async fn ensure_child(
    db: &mut SqliteConnection,
    parent: &str,
    child: &TaskId,
) -> Result<sqlx::sqlite::SqliteRow> {
    sqlx::query(&format!(
        "SELECT r.state, r.lease_generation FROM {SCOPED_RUNS} AND r.child_task_id = ?2"
    ))
    .bind(parent)
    .bind(child.0.to_string())
    .fetch_optional(db)
    .await?
    .ok_or_else(|| anyhow::anyhow!("subagent.not_found_or_forbidden"))
}

fn parse_state(value: &str) -> Result<SubagentState> {
    Ok(serde_json::from_value(json!(value))?)
}

async fn set_state(
    db: &mut SqliteConnection,
    child: &str,
    parent: &str,
    generation: i64,
    state: SubagentState,
    reason: Option<&str>,
    at: &str,
) -> Result<()> {
    let serialized = serde_json::to_value(state)?;
    let previous: String =
        sqlx::query_scalar("SELECT state FROM subagent_runs WHERE child_task_id = ?")
            .bind(child)
            .fetch_one(&mut *db)
            .await?;
    let changed = sqlx::query(
        "UPDATE subagent_runs SET state = ?, state_reason = ?, lease_generation = ?,
         revision = revision + 1, updated_at = ? WHERE child_task_id = ?
         AND lease_generation IN (?, ?)",
    )
    .bind(serialized.as_str())
    .bind(reason)
    .bind(generation)
    .bind(at)
    .bind(child)
    .bind(generation)
    .bind(generation - i64::from(state == SubagentState::Running))
    .execute(&mut *db)
    .await?
    .rows_affected();
    ensure!(changed == 1, "subagent.stale_lease");
    append_event(db, parent, Uuid::new_v4(), TaskEventKind::SubagentStateChanged,
        json!({ "child_id": child, "from": previous, "state": state, "reason_code": reason, "generation": generation }), at).await?;
    Ok(())
}

async fn settle(
    db: &mut SqliteConnection,
    child: &str,
    parent: &str,
    generation: i64,
    state: SubagentState,
    reason: Option<&str>,
    at: &str,
) -> Result<()> {
    let lifecycle = match state {
        SubagentState::Completed => "COMPLETED",
        SubagentState::Canceled => "CANCELED",
        _ => "FAILED",
    };
    let changed = sqlx::query(
        "UPDATE tasks SET lifecycle_state = ?, lease_until_us = NULL, updated_at = ?
         WHERE task_id = ? AND lease_generation = ?",
    )
    .bind(lifecycle)
    .bind(at)
    .bind(child)
    .bind(generation)
    .execute(&mut *db)
    .await?
    .rows_affected();
    ensure!(changed == 1, "subagent.stale_lease");
    sqlx::query(
        "UPDATE subagent_budget_reservations SET state = 'RELEASED', updated_at = ?
                 WHERE child_task_id = ? AND state = 'RESERVED'",
    )
    .bind(at)
    .bind(child)
    .execute(&mut *db)
    .await?;
    set_state(db, child, parent, generation, state, reason, at).await
}

pub(super) async fn fence_parent(
    store: &SqliteRuntimeStateStore,
    task: &TaskId,
    now: OffsetDateTime,
) -> Result<()> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let parent = task.0.to_string();
    let changed = sqlx::query(
        "UPDATE tasks SET delegation_stopped_at_us = ?
         WHERE task_id = ? AND subagent_preset = 'readonly' AND delegation_stopped_at_us IS NULL",
    )
    .bind(epoch_us(now))
    .bind(&parent)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed == 0 {
        tx.commit().await?;
        return Ok(());
    }
    let at = format_timestamp(now)?;
    let pending = sqlx::query(
        "SELECT plan_id, expires_at_us FROM delegated_task_plans
         WHERE parent_task_id = ? AND request_key IS NOT NULL AND state = 'drafted'",
    )
    .bind(&parent)
    .fetch_all(&mut *tx)
    .await?;
    for row in pending {
        decide(
            &mut tx,
            Uuid::parse_str(row.get("plan_id"))?,
            &parent,
            None,
            "subagent.parent_canceled",
            "subagent.parent_canceled",
            row.get("expires_at_us"),
            &at,
        )
        .await?;
    }
    let children = sqlx::query(
        "SELECT child_task_id, state, lease_generation FROM subagent_runs
         WHERE parent_task_id = ? AND state IN ('QUEUED','RUNNING')",
    )
    .bind(&parent)
    .fetch_all(&mut *tx)
    .await?;
    for row in children {
        let child = row.get("child_task_id");
        let generation = row.get("lease_generation");
        if row.get::<&str, _>("state") == "QUEUED" {
            settle(
                &mut tx,
                child,
                &parent,
                generation,
                SubagentState::Canceled,
                Some("subagent.parent_canceled"),
                &at,
            )
            .await?;
        } else {
            set_state(
                &mut tx,
                child,
                &parent,
                generation,
                SubagentState::Cancelling,
                Some("subagent.parent_canceled"),
                &at,
            )
            .await?;
        }
    }
    tx.commit().await?;
    notify_parent(store, task.clone()).await;
    Ok(())
}

async fn reconcile(
    store: &SqliteRuntimeStateStore,
    now: OffsetDateTime,
    enabled: bool,
    startup: bool,
) -> Result<()> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let now_us = epoch_us(now);
    let at = format_timestamp(now)?;
    if startup {
        // Foreground turns are process-local. A surviving row cannot be evidence that its
        // original caller is alive after restart.
        sqlx::query(
            "UPDATE tasks SET delegation_stopped_at_us = ? WHERE subagent_preset = 'readonly'
             AND delegation_stopped_at_us IS NULL",
        )
        .bind(now_us)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE tasks SET lifecycle_state = 'FAILED', updated_at = ?1
             WHERE lifecycle_state = 'EXECUTING' AND lease_until_us IS NULL
               AND EXISTS (SELECT 1 FROM task_graph_edges e
                           WHERE e.child_task_id = tasks.task_id AND e.relationship_kind = 'delegated_subtask')
               AND NOT EXISTS (SELECT 1 FROM subagent_runs r WHERE r.child_task_id = tasks.task_id)",
        ).bind(&at).execute(&mut *tx).await?;
    }
    let pending = sqlx::query(
        "SELECT p.plan_id, p.parent_task_id, p.expires_at_us FROM delegated_task_plans p
         LEFT JOIN active_subagent_parents active ON active.task_id = p.parent_task_id
         WHERE p.request_key IS NOT NULL AND p.state = 'drafted'
          AND (?1 OR NOT ?2 OR p.expires_at_us <= ?3 OR active.task_id IS NULL)",
    )
    .bind(startup)
    .bind(enabled)
    .bind(now_us)
    .fetch_all(&mut *tx)
    .await?;
    let mut notices = Vec::new();
    for plan in pending {
        let parent: &str = plan.get("parent_task_id");
        let expires: i64 = plan.get("expires_at_us");
        let reason = if expires <= now_us {
            "subagent.plan_expired"
        } else {
            "subagent.parent_inactive"
        };
        decide(
            &mut tx,
            Uuid::parse_str(plan.get("plan_id"))?,
            parent,
            None,
            reason,
            reason,
            expires,
            &at,
        )
        .await?;
        notices.push(TaskId(Uuid::parse_str(parent)?));
    }
    let rows = sqlx::query(
        "SELECT r.child_task_id, r.parent_task_id, r.state, t.lease_generation, t.attempt_count,
                (NOT ?1 OR r.deadline_us <= ?2 OR t.delegation_stopped_at_us IS NOT NULL
                    OR p.task_id IS NULL OR s.governance_stop_required <> 0) AS stop,
                (t.lease_until_us IS NULL OR t.lease_until_us <= ?2) AS lease_expired,
                EXISTS (SELECT 1 FROM task_events e WHERE e.task_id = t.task_id
                    AND e.event_kind = 'subagent.dispatch.committed') AS dispatched
         FROM subagent_runs r JOIN tasks t ON t.task_id = r.child_task_id
         JOIN sessions s ON s.session_id = r.child_session_id
         LEFT JOIN active_subagent_parents p ON p.task_id = r.parent_task_id AND p.owner_id = r.owner_id
             AND p.project_id IS r.project_id AND p.workspace_id = r.workspace_id
         WHERE r.state IN ('QUEUED','RUNNING','CANCELLING')
          AND (NOT ?1 OR r.deadline_us <= ?2 OR t.delegation_stopped_at_us IS NOT NULL
            OR p.task_id IS NULL OR s.governance_stop_required <> 0
            OR (r.state IN ('RUNNING','CANCELLING') AND (t.lease_until_us IS NULL OR t.lease_until_us <= ?2)))",
    ).bind(enabled).bind(now_us).fetch_all(&mut *tx).await?;
    for row in rows {
        let child: &str = row.get("child_task_id");
        let parent: &str = row.get("parent_task_id");
        let generation = row.get("lease_generation");
        let stop: bool = row.get("stop");
        let expired: bool = row.get("lease_expired");
        let dispatched: bool = row.get("dispatched");
        let state = parse_state(row.get("state"))?;
        match state {
            SubagentState::Cancelling if !expired => continue,
            SubagentState::Cancelling => {
                settle(
                    &mut tx,
                    child,
                    parent,
                    generation,
                    SubagentState::Canceled,
                    Some("subagent.canceled"),
                    &at,
                )
                .await?;
            }
            SubagentState::Queued if stop => {
                settle(
                    &mut tx,
                    child,
                    parent,
                    generation,
                    SubagentState::Canceled,
                    Some("subagent.canceled"),
                    &at,
                )
                .await?;
            }
            SubagentState::Running if stop && !expired => {
                set_state(
                    &mut tx,
                    child,
                    parent,
                    generation,
                    SubagentState::Cancelling,
                    Some("subagent.stop_requested"),
                    &at,
                )
                .await?;
            }
            SubagentState::Running
                if !stop && !dispatched && row.get::<i64, _>("attempt_count") < 2 =>
            {
                sqlx::query("UPDATE tasks SET lifecycle_state = 'QUEUED', claimed_by = NULL,
                    lease_until_us = NULL, updated_at = ? WHERE task_id = ? AND lease_generation = ?")
                    .bind(&at).bind(child).bind(generation).execute(&mut *tx).await?;
                set_state(
                    &mut tx,
                    child,
                    parent,
                    generation,
                    SubagentState::Queued,
                    Some("subagent.lease_recovered"),
                    &at,
                )
                .await?;
            }
            _ => {
                let (target, reason) = if dispatched {
                    (SubagentState::Unknown, "subagent.execution_state_unknown")
                } else if stop {
                    (SubagentState::Canceled, "subagent.canceled")
                } else {
                    (SubagentState::Failed, "subagent.lease_retry_exhausted")
                };
                settle(
                    &mut tx,
                    child,
                    parent,
                    generation,
                    target,
                    Some(reason),
                    &at,
                )
                .await?;
            }
        }
        notices.push(TaskId(Uuid::parse_str(parent)?));
    }
    tx.commit().await?;
    for parent in notices {
        notify_parent(store, parent).await;
    }
    Ok(())
}
