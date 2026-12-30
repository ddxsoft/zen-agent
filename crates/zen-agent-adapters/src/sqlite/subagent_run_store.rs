use std::collections::BTreeSet;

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
    ChildLease, ChildTerminal, ClaimChild, ClaimResearchResume, DelegationParent, DispatchCommit, DispatchIntent,
    NewResearchRoot, ResearchCredentialCheck, ResearchEvidenceRef, SubagentChange, SubagentList,
    ResearchResultEvidence, ResearchResultEvidencePage, ResearchResultEvidenceRequest, ResearchResumeLease,
    SubagentResultPage, SubagentRunStorePort, SubagentSnapshot, RESEARCH_MAX_EVIDENCE,
};

use super::{
    session_store::format_timestamp,
    subagent_plan_store::{append_event, decide, dimensions, epoch_us, notify_parent},
    SqliteRuntimeStateStore,
};

const LIVE_LEASE: &str =
    "SELECT EXISTS (SELECT 1 FROM tasks t JOIN subagent_runs r ON r.child_task_id = t.task_id
      LEFT JOIN active_subagent_parents p ON p.task_id = r.parent_task_id AND p.owner_id = r.owner_id
        AND p.project_id IS r.project_id AND p.workspace_id = r.workspace_id
      LEFT JOIN authorized_research_children research ON research.child_task_id = r.child_task_id
      JOIN sessions s ON s.session_id = r.child_session_id AND s.governance_stop_required = 0
      WHERE t.task_id = ?1 AND t.claimed_by = ?2 AND t.lease_generation = ?3
        AND r.lease_generation = ?3 AND t.lease_until_us > ?4 AND r.deadline_us > ?4
        AND t.delegation_stopped_at_us IS NULL AND t.lifecycle_state IN ('EXECUTING','WAITING_TOOL')
        AND r.state = 'RUNNING' AND ((r.preset = 'readonly' AND p.task_id IS NOT NULL)
          OR (r.preset = 'web_research' AND research.deadline_us > ?4 AND research.credential_id=?5)))";

async fn live(db: &mut SqliteConnection, lease: &ChildLease, now_us: i64) -> Result<bool> {
    Ok(sqlx::query_scalar(LIVE_LEASE)
        .bind(lease.child_id.0.to_string())
        .bind(lease.worker.to_string())
        .bind(lease.generation)
        .bind(now_us)
        .bind(lease.credential_id.map(|id| id.to_string()))
        .fetch_one(db)
        .await?)
}

#[async_trait]
impl SubagentRunStorePort for SqliteRuntimeStateStore {
    async fn check_research_credential(&self, lease: &ChildLease, check: &ResearchCredentialCheck) -> Result<zen_agent_domain::DelegatedResearchScope> {
        let mut tx = self.read_pool.begin().await?;
        ensure!(lease.scope.preset == SubagentPreset::WebResearch
            && live(&mut tx, lease, epoch_us(check.now)).await?, "subagent.credential_required");
        let binding = super::subagent_plan_store::verify_credential_binding(&mut tx, lease, check).await?;
        tx.commit().await?;
        Ok(binding)
    }
    async fn open_research_root(&self, root: NewResearchRoot) -> Result<()> {
        super::delegation_root_store::open(self, root).await
    }
    async fn seal_research_root(&self, root: &TaskId, now: OffsetDateTime) -> Result<()> {
        super::delegation_root_store::seal(self, root, now).await
    }
    async fn close_research_root(&self, root: &TaskId, reason: &str, now: OffsetDateTime) -> Result<()> {
        fence_parent_with_reason(self, root, now, reason, true).await
    }
    async fn claim_foreground_research_merge(&self, parent: &DelegationParent, now: OffsetDateTime) -> Result<bool> {
        super::delegation_root_store::claim_foreground_merge(self, parent, now).await
    }
    async fn claim_research_resume(&self, claim: ClaimResearchResume) -> Result<Option<ResearchResumeLease>> {
        super::research_resume_store::claim(self, claim).await
    }
    async fn renew_research_resume(
        &self, key: &zen_agent_ports::ResearchRunKey, now: OffsetDateTime, lease_secs: u32,
    ) -> Result<Option<i64>> {
        super::research_resume_store::renew(self, key, now, lease_secs).await
    }
    async fn publish_research_resume(
        &self, key: &zen_agent_ports::ResearchRunKey, report: &str, now: OffsetDateTime,
    ) -> Result<i64> {
        super::research_resume_store::publish(self, key, report, now).await
    }
    async fn check_research_resume(
        &self, key: &zen_agent_ports::ResearchRunKey, policy_digest: &str,
        scope: &zen_agent_domain::DelegatedResearchScope, now: OffsetDateTime,
    ) -> Result<()> {
        super::research_resume_store::check(self, key, policy_digest, scope, now).await
    }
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
            "SELECT s.*, r.preset FROM subagent_results s JOIN subagent_runs r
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
                preset: serde_json::from_value(json!(row.get::<&str, _>("preset")))?,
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

    async fn project_research_result_evidence(
        &self,
        parent: &DelegationParent,
        child: &TaskId,
        page: ResearchResultEvidenceRequest<'_>,
    ) -> Result<ResearchResultEvidence> {
        super::subagent_evidence_store::project(self, parent, child, page).await
    }

    async fn read_projected_research_evidence(
        &self,
        parent: &DelegationParent,
        ids: &[&str],
        now: OffsetDateTime,
    ) -> Result<Vec<ResearchResultEvidencePage>> {
        super::subagent_evidence_store::read_projected(self, parent, ids, now).await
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
        if matches!(state, SubagentState::Canceled | SubagentState::Cancelling) {
            revoke_child_credential(&mut tx, &child_id, epoch_us(now), "subagent.cancel_requested", &at).await?;
        }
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
        // Favor unserved parents only for the first lease interval. Older work
        // is FIFO, so new arrivals cannot indefinitely displace a waiting sibling.
        let row = sqlx::query(
            "SELECT r.*, t.lease_generation AS prior_generation, t.turn_id, e.scope_json, d.credential_id,
                    (SELECT COUNT(*) FROM subagent_runs sibling
                     JOIN tasks slot ON slot.task_id = sibling.child_task_id
                     WHERE sibling.parent_task_id = r.parent_task_id
                       AND sibling.state IN ('RUNNING','CANCELLING') AND slot.lease_until_us > ?1) AS active_siblings,
                    (SELECT reserved FROM subagent_budget_reservations WHERE child_task_id = t.task_id
                        AND dimension = 'model_steps' AND state = 'RESERVED') AS model_steps,
                    (SELECT reserved FROM subagent_budget_reservations WHERE child_task_id = t.task_id
                        AND dimension = 'input_tokens' AND state = 'RESERVED') AS input_tokens,
                    (SELECT reserved FROM subagent_budget_reservations WHERE child_task_id = t.task_id
                        AND dimension = 'output_tokens' AND state = 'RESERVED') AS output_tokens
               FROM subagent_runs r
               JOIN tasks t ON t.task_id = r.child_task_id
               JOIN task_graph_edges e ON e.child_task_id = t.task_id AND e.parent_task_id = r.parent_task_id
                LEFT JOIN active_subagent_parents p ON p.task_id = r.parent_task_id AND p.owner_id = r.owner_id
                 AND p.project_id IS r.project_id AND p.workspace_id = r.workspace_id
                LEFT JOIN authorized_research_children research ON research.child_task_id = r.child_task_id
               JOIN delegated_task_plans d ON d.child_task_id = t.task_id AND d.state = 'approved'
                 AND d.request_key = r.request_key AND d.parent_task_id = r.parent_task_id
               JOIN sessions s ON s.session_id = r.child_session_id AND s.governance_stop_required = 0
                 AND s.session_kind = 'subagent'
              WHERE r.state = 'QUEUED' AND r.deadline_us > ?1
                AND ((r.preset = 'readonly' AND p.task_id IS NOT NULL)
                  OR (r.preset = 'web_research' AND research.deadline_us > ?1))
                AND t.lifecycle_state = 'QUEUED' AND t.claimed_by IS NULL AND t.attempt_count < 2
                AND t.delegation_stopped_at_us IS NULL
                AND active_siblings < ?2
              ORDER BY CASE WHEN julianday(r.created_at) <= julianday(?1/1000000.0 - ?3, 'unixepoch')
                            THEN -1 ELSE active_siblings END,
                       julianday(r.created_at), r.rowid LIMIT 1",
        ).bind(now_us).bind(request.max_running).bind(request.lease_secs)
            .fetch_optional(&mut *tx).await?;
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
            credential_id: row.get::<Option<String>, _>("credential_id").map(|id| Uuid::parse_str(&id)).transpose()?,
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
        if let Some(credential) = intent.lease.credential_id {
            // The child attempt is charged here, never through the ordinary
            // research model-step counter. Projection lives in the same tx.
            let changed=sqlx::query("UPDATE research_runs SET model_steps_used=model_steps_used+1
               WHERE task_id=? AND root_task_id=? AND credential_id=? AND ended_at IS NULL
               AND expires_at>?")
                .bind(&child_id).bind(intent.lease.parent_id.0.to_string()).bind(credential.to_string())
                .bind(intent.now.unix_timestamp()).execute(&mut *tx).await?.rows_affected();
            ensure!(changed==1,"research.state_unavailable");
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
            "SELECT r.state, r.preset, t.claimed_by, t.lease_generation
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
                    ChildTerminal::Failed => {
                        (SubagentState::Failed, Some("subagent.execution_failed"))
                    }
                    ChildTerminal::Canceled => (SubagentState::Canceled, Some("subagent.canceled")),
                    completed => {
                        let preset: &str = row.get("preset");
                        let (summary, body, sources, gaps, evidence_json) = match completed {
                            ChildTerminal::Completed { summary, body, sources, gaps } => {
                                ensure!(preset == "readonly", "subagent.invalid_result");
                                (summary, body, sources, gaps, String::from("[]"))
                            }
                            ChildTerminal::CompletedResearch { summary, body, sources, gaps, evidence } => {
                                ensure!(preset == "web_research" && gaps.len() <= 16, "subagent.invalid_result");
                                verify_result_evidence(&mut tx, &child, &evidence).await?;
                                (summary, body, sources, gaps, serde_json::to_string(&evidence)?)
                            }
                            _ => unreachable!(),
                        };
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
                             body_json, body_bytes, body_digest, result_ref, sources_json, gaps_json, created_at,
                             evidence_json, sealed_generation)
                             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                        ).bind(&child).bind(&parent)
                            .bind(&summary).bind(domain_digest("subagent-summary", summary.as_bytes())?.as_str())
                            .bind(&body_json).bind(i64::try_from(body_json.len())?)
                            .bind(domain_digest("subagent-body", body_json.as_bytes())?.as_str())
                            .bind(&result_ref).bind(serde_json::to_string(&sources)?)
                            .bind(serde_json::to_string(&gaps)?).bind(&at).bind(evidence_json)
                            .bind(lease.generation)
                            .execute(&mut *tx).await?;
                        sqlx::query(
                            "UPDATE subagent_runs SET result_ref = ? WHERE child_task_id = ?",
                        )
                        .bind(&result_ref)
                        .bind(&child)
                        .execute(&mut *tx)
                        .await?;
                        (SubagentState::Completed, None)
                    }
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
        readonly_enabled: bool,
        research_enabled: bool,
        startup: bool,
    ) -> Result<()> {
        reconcile(self, now, readonly_enabled, research_enabled, startup).await
    }
}

async fn verify_result_evidence(
    db: &mut SqliteConnection,
    child: &str,
    evidence: &[ResearchEvidenceRef],
) -> Result<()> {
    ensure!(evidence.len() <= RESEARCH_MAX_EVIDENCE as usize, "subagent.invalid_result");
    let mut ids = BTreeSet::new();
    for reference in evidence {
        ensure!(ids.insert(&reference.evidence_id), "subagent.invalid_result");
        let stored: Option<String> = sqlx::query_scalar(
            "SELECT reference_json FROM research_run_evidence WHERE task_id = ? AND evidence_id = ?",
        )
        .bind(child)
        .bind(&reference.evidence_id)
        .fetch_optional(&mut *db)
        .await?;
        let stored = stored.as_deref().map(serde_json::from_str::<ResearchEvidenceRef>).transpose()?;
        ensure!(stored.as_ref() == Some(reference), "subagent.invalid_result");
    }
    Ok(())
}

// Parent-task reads can outlive the foreground turn, but never the current ownership
// or project authorization. The edge is required even when the child ID is known.
const SCOPED_RUNS: &str = "subagent_runs r
    JOIN tasks p ON p.task_id = r.parent_task_id AND p.session_id = r.parent_session_id
        AND p.owner_id = r.owner_id AND p.workspace_id = r.workspace_id AND p.project_id IS r.project_id
    JOIN task_graph_edges edge ON edge.parent_task_id = p.task_id AND edge.child_task_id = r.child_task_id
        AND edge.relationship_kind = 'delegated_subtask'
    WHERE r.parent_task_id = ?1 AND r.preset IN ('readonly','web_research')";

pub(super) async fn authorize_parent(db: &mut SqliteConnection, parent: &DelegationParent) -> Result<()> {
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tasks t JOIN sessions s ON s.session_id = t.session_id
            WHERE t.task_id = ? AND t.session_id = ? AND t.turn_id = ? AND s.owner_id = ?
              AND t.owner_id = s.owner_id AND t.project_id IS s.project_id AND t.workspace_id = s.workspace_id
              AND (t.subagent_preset = 'readonly' OR (t.subagent_preset='web_research' AND EXISTS(
                 SELECT 1 FROM delegation_roots r WHERE r.root_task_id=t.task_id AND r.session_id=s.session_id
                  AND r.owner_id=s.owner_id AND r.project_id IS s.project_id AND r.workspace_id=s.workspace_id)))
              AND s.session_kind = 'user' AND s.governance_stop_required = 0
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
    let closed = sqlx::query("UPDATE research_runs SET ended_at = unixepoch(?1)
        WHERE task_id = ?2 AND credential_id IS NOT NULL AND ended_at IS NULL")
        .bind(at).bind(child).execute(&mut *db).await?.rows_affected();
    if closed != 0 {
        super::research_run_store::release_parts(db, child, None).await?;
    }
    // The terminal result and revocation share the enclosing transaction. A
    // credential that has finished cannot become usable again.
    sqlx::query("UPDATE delegated_research_credentials SET state='REVOKED',revoked_at_us=CAST(unixepoch(?1) AS INTEGER)*1000000,
        revoke_reason=?2,updated_at=?1 WHERE child_task_id=?3 AND state='ACTIVE'")
        .bind(at).bind(reason.unwrap_or("subagent.child_terminal")).bind(child).execute(&mut *db).await?;
    set_state(db, child, parent, generation, state, reason, at).await
}

async fn revoke_child_credential(db: &mut SqliteConnection, child: &str, now_us: i64, reason: &str, at: &str) -> Result<()> {
    sqlx::query("UPDATE delegated_research_credentials SET state='REVOKED',revoked_at_us=?,revoke_reason=?,updated_at=?
        WHERE child_task_id=? AND state='ACTIVE'")
        .bind(now_us).bind(reason).bind(at).bind(child).execute(db).await?;
    Ok(())
}

pub(super) async fn fence_parent(
    store: &SqliteRuntimeStateStore,
    task: &TaskId,
    now: OffsetDateTime,
) -> Result<()> {
    fence_parent_with_reason(store, task, now, "subagent.parent_canceled", false).await
}

async fn fence_parent_with_reason(
    store: &SqliteRuntimeStateStore,
    task: &TaskId,
    now: OffsetDateTime,
    reason: &str,
    research_only: bool,
) -> Result<()> {
    ensure!(!reason.is_empty() && reason.len() <= 128, "subagent.invalid_stop_reason");
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let task_id = task.0.to_string();
    let parent: String = if research_only {
        task_id
    } else {
        sqlx::query_scalar(
            "SELECT COALESCE((SELECT root_task_id FROM subagent_resume_requests
             WHERE resume_task_id=?1 AND state='STARTED'),?1)",
        )
        .bind(task_id)
        .fetch_one(&mut *tx)
        .await?
    };
    let research: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM delegation_roots WHERE root_task_id=?)")
        .bind(&parent).fetch_one(&mut *tx).await?;
    ensure!(!research_only || research, "subagent.not_found_or_forbidden");
    let at = format_timestamp(now)?;
    if research {
        super::delegation_root_store::close_in_tx(&mut tx, &parent, now, reason, &at).await?;
    }
    let changed = sqlx::query(
        "UPDATE tasks SET delegation_stopped_at_us = ?
         WHERE task_id = ? AND (subagent_preset = 'readonly' OR (? AND subagent_preset='web_research'))
           AND delegation_stopped_at_us IS NULL",
    )
    .bind(epoch_us(now))
    .bind(&parent)
    .bind(research)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed == 0 && !research {
        tx.commit().await?;
        return Ok(());
    }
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
            reason,
            reason,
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
                Some(reason),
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
                Some(reason),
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
    readonly_enabled: bool,
    research_enabled: bool,
    startup: bool,
) -> Result<()> {
    // Current scope is rechecked by the authority view on every dispatch. The
    // coordinator also persists closure/revocation so regaining access cannot
    // reactivate a stopped research credential.
    let stopped: Vec<String> = sqlx::query_scalar("SELECT r.root_task_id FROM delegation_roots r
        WHERE r.state<>'CLOSED' AND (NOT ?1 OR r.deadline_us<=?2 OR NOT EXISTS (
          SELECT 1 FROM authorized_research_roots a WHERE a.root_task_id=r.root_task_id))")
        .bind(research_enabled).bind(epoch_us(now)).fetch_all(&store.read_pool).await?;
    let reason = if research_enabled {
        "subagent.research_root_stopped"
    } else {
        "subagent.disabled"
    };
    for id in stopped {
        fence_parent_with_reason(store, &TaskId(Uuid::parse_str(&id)?), now, reason, true).await?;
    }
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let now_us = epoch_us(now);
    let at = format_timestamp(now)?;
    sqlx::query("UPDATE delegated_research_credentials SET state='EXPIRED',updated_at=? WHERE state='ACTIVE' AND expires_at_us<=?")
        .bind(&at).bind(now_us).execute(&mut *tx).await?;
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
          AND (?1 OR NOT ?2 OR p.expires_at_us <= ?3 OR (active.task_id IS NULL AND NOT EXISTS (
             SELECT 1 FROM authorized_research_roots r JOIN tasks t ON t.task_id=r.root_task_id
             WHERE r.root_task_id=p.parent_task_id AND r.state='OPEN' AND r.deadline_us>?3
               AND t.lifecycle_state IN ('EXECUTING','WAITING_TOOL'))))",
    )
    .bind(startup)
    .bind(readonly_enabled)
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
                ((r.preset = 'readonly' AND NOT ?1) OR r.deadline_us <= ?2 OR t.delegation_stopped_at_us IS NOT NULL
                    OR NOT ((r.preset='readonly' AND p.task_id IS NOT NULL)
                        OR (r.preset='web_research' AND COALESCE(research.deadline_us > ?2, 0)))
                    OR s.governance_stop_required <> 0) AS stop,
                ((?3 AND r.preset = 'readonly') OR t.lease_until_us IS NULL
                  OR t.lease_until_us <= ?2) AS lease_expired,
                EXISTS (SELECT 1 FROM task_events e WHERE e.task_id = t.task_id
                    AND e.event_kind = 'subagent.dispatch.committed') AS dispatched
         FROM subagent_runs r JOIN tasks t ON t.task_id = r.child_task_id
         JOIN sessions s ON s.session_id = r.child_session_id
         LEFT JOIN active_subagent_parents p ON p.task_id = r.parent_task_id AND p.owner_id = r.owner_id
             AND p.project_id IS r.project_id AND p.workspace_id = r.workspace_id
         LEFT JOIN authorized_research_children research ON research.child_task_id = r.child_task_id
         WHERE r.state IN ('QUEUED','RUNNING','CANCELLING')
          AND ((r.preset = 'readonly' AND NOT ?1) OR r.deadline_us <= ?2 OR t.delegation_stopped_at_us IS NOT NULL
             OR NOT ((r.preset='readonly' AND p.task_id IS NOT NULL)
                  OR (r.preset='web_research' AND COALESCE(research.deadline_us > ?2, 0)))
             OR s.governance_stop_required <> 0
            OR (r.state IN ('RUNNING','CANCELLING') AND (t.lease_until_us IS NULL OR t.lease_until_us <= ?2)))",
    ).bind(readonly_enabled).bind(now_us).bind(startup).fetch_all(&mut *tx).await?;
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
    if research_enabled {
        super::research_resume_store::coordinate(&mut tx, now, &at, startup).await?;
    }
    tx.commit().await?;
    for parent in notices {
        notify_parent(store, parent).await;
    }
    Ok(())
}
