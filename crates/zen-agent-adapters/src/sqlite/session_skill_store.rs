use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use sqlx::{Row, Sqlite, Transaction};
use uuid::Uuid;
use zen_agent_domain::{
    SessionId, SessionSkillAttachment, SessionSkillIdentityValue, SessionSkillReasonCode,
    SessionSkillState, SkillAttachmentBudgetProjection, SkillAttachmentContentIdentity,
    SkillAttachmentProposal, SkillAttachmentProposalId, SkillAttachmentProposalStatus,
    SkillAttachmentResolutionSource, MAX_ACTIVE_SESSION_SKILLS,
};
use zen_agent_ports::{
    CleanupSessionSkillProposalEvent, CleanupSessionSkillProposalsOutcome,
    CleanupSessionSkillProposalsRequest, CompareAndSwapSessionSkillStateOutcome,
    CompareAndSwapSessionSkillStateRequest, ConfirmSessionSkillAttachmentOutcome,
    ConfirmSessionSkillAttachmentRequest, InsertPendingSkillProposalOutcome,
    InsertPendingSkillProposalRequest, ResolveSkillProposalOutcome, ResolveSkillProposalRequest,
    SessionSkillConfirmationStorePort, SessionSkillMetricReasonCount, SessionSkillMetricsQuery,
    SessionSkillMetricsRollup, SessionSkillOperationsStorePort, SessionSkillStateStorePort,
    SessionSkillStoreCounts, SkillAttachmentProposalStorePort, MAX_SESSION_SKILL_REASON_BUCKETS,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl SkillAttachmentProposalStorePort for SqliteRuntimeStateStore {
    async fn get_proposal(
        &self,
        session_id: &SessionId,
        proposal_id: &SkillAttachmentProposalId,
    ) -> Result<Option<SkillAttachmentProposal>> {
        let row = sqlx::query(
            r#"
            SELECT proposal_id, session_id, stable_skill_name, content_identity_json,
                   content_identity_digest, attachment_decision_digest, budget_projection_json,
                   reason_codes_json, status, created_at, expires_at, resolved_at,
                   resolution_source
            FROM skill_attachment_proposals
            WHERE session_id = ?1 AND proposal_id = ?2
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(proposal_id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;
        row.map(map_proposal_row).transpose()
    }

    async fn list_pending_proposals(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<SkillAttachmentProposal>> {
        let rows = sqlx::query(
            r#"
            SELECT proposal_id, session_id, stable_skill_name, content_identity_json,
                   content_identity_digest, attachment_decision_digest, budget_projection_json,
                   reason_codes_json, status, created_at, expires_at, resolved_at,
                   resolution_source
            FROM skill_attachment_proposals
            WHERE session_id = ?1 AND status = 'pending'
            ORDER BY created_at ASC, proposal_id ASC
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_all(&self.read_pool)
        .await?;
        rows.into_iter().map(map_proposal_row).collect()
    }

    async fn insert_pending_proposal(
        &self,
        request: InsertPendingSkillProposalRequest,
    ) -> Result<InsertPendingSkillProposalOutcome> {
        if request.proposal.status != SkillAttachmentProposalStatus::Pending {
            return Err(anyhow!("proposal insert requires pending status"));
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current_pending =
            load_pending_proposals_tx(&mut tx, &request.proposal.session_id).await?;

        if let Some(existing) = current_pending
            .iter()
            .find(|existing| existing.same_preview_binding(&request.proposal))
        {
            let existing = existing.clone();
            tx.commit().await?;
            return Ok(InsertPendingSkillProposalOutcome::Reused(existing));
        }

        let current_ids = current_pending
            .iter()
            .map(|proposal| proposal.proposal_id.clone())
            .collect::<BTreeSet<_>>();
        if current_ids != request.expected_pending_ids {
            tx.rollback().await?;
            return Ok(InsertPendingSkillProposalOutcome::Conflict { current_pending });
        }

        let requested_name = &request.proposal.skill_identity.stable_skill_name;
        for proposal_id in &request.supersede_pending_ids {
            let Some(existing) = current_pending
                .iter()
                .find(|proposal| &proposal.proposal_id == proposal_id)
            else {
                tx.rollback().await?;
                return Err(anyhow!("supersede proposal is not pending in this session"));
            };
            if &existing.skill_identity.stable_skill_name != requested_name {
                tx.rollback().await?;
                return Err(anyhow!("supersede proposal targets another skill"));
            }
        }

        for proposal_id in &request.supersede_pending_ids {
            let existing = current_pending
                .iter()
                .find(|proposal| &proposal.proposal_id == proposal_id)
                .expect("supersede proposal validated");
            let replacement = existing.transition(
                SkillAttachmentProposalStatus::Superseded,
                request.proposal.created_at,
                SkillAttachmentResolutionSource::ServiceSupersede,
                vec![SessionSkillReasonCode::ProposalSuperseded],
            )?;
            update_proposal_tx(
                &mut tx,
                &replacement,
                SkillAttachmentProposalStatus::Pending,
            )
            .await?;
        }

        insert_proposal_tx(&mut tx, &request.proposal).await?;
        tx.commit().await?;
        Ok(InsertPendingSkillProposalOutcome::Created(request.proposal))
    }

    async fn resolve_proposal(
        &self,
        request: ResolveSkillProposalRequest,
    ) -> Result<ResolveSkillProposalOutcome> {
        validate_resolution_request(&request)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let Some(current) =
            load_proposal_tx(&mut tx, &request.session_id, &request.proposal_id).await?
        else {
            tx.rollback().await?;
            return Ok(ResolveSkillProposalOutcome::NotFound);
        };
        if current.status == request.replacement.status {
            tx.commit().await?;
            return Ok(ResolveSkillProposalOutcome::Idempotent(current));
        }
        if current.status != request.expected_status {
            tx.rollback().await?;
            return Ok(ResolveSkillProposalOutcome::Conflict { current });
        }
        let affected =
            update_proposal_tx(&mut tx, &request.replacement, request.expected_status).await?;
        if affected != 1 {
            let current = load_proposal_tx(&mut tx, &request.session_id, &request.proposal_id)
                .await?
                .ok_or_else(|| anyhow!("proposal disappeared during resolution"))?;
            tx.rollback().await?;
            return Ok(ResolveSkillProposalOutcome::Conflict { current });
        }
        tx.commit().await?;
        Ok(ResolveSkillProposalOutcome::Resolved(request.replacement))
    }
}

#[async_trait]
impl SessionSkillStateStorePort for SqliteRuntimeStateStore {
    async fn get_session_skill_state(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionSkillState>> {
        let mut tx = self.read_pool.begin().await?;
        let state = load_state_tx(&mut tx, session_id).await?;
        tx.commit().await?;
        Ok(state)
    }

    async fn compare_and_swap_session_skill_state(
        &self,
        request: CompareAndSwapSessionSkillStateRequest,
    ) -> Result<CompareAndSwapSessionSkillStateOutcome> {
        validate_state_replacement(&request)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let next_revision = i64::try_from(request.replacement.revision)?;
        let expected_revision = i64::try_from(request.expected_revision)?;

        let updated = sqlx::query(
            r#"
            UPDATE session_skill_states
            SET revision = ?3, updated_at = ?4, active_stage = ?5
            WHERE session_id = ?1 AND revision = ?2
            "#,
        )
        .bind(request.session_id.0.to_string())
        .bind(expected_revision)
        .bind(next_revision)
        .bind(format_timestamp(request.replacement.updated_at)?)
        .bind(request.replacement.active_stage.as_deref())
        .execute(&mut *tx)
        .await?
        .rows_affected();

        let applied = if updated == 1 {
            true
        } else if request.expected_revision == 0 {
            sqlx::query(
                r#"
                INSERT INTO session_skill_states (session_id, revision, updated_at, active_stage)
                VALUES (?1, ?2, ?3, ?4)
                ON CONFLICT(session_id) DO NOTHING
                "#,
            )
            .bind(request.session_id.0.to_string())
            .bind(next_revision)
            .bind(format_timestamp(request.replacement.updated_at)?)
            .bind(request.replacement.active_stage.as_deref())
            .execute(&mut *tx)
            .await?
            .rows_affected()
                == 1
        } else {
            false
        };

        if !applied {
            let current = load_state_tx(&mut tx, &request.session_id).await?;
            tx.rollback().await?;
            return Ok(CompareAndSwapSessionSkillStateOutcome::Conflict { current });
        }

        sqlx::query("DELETE FROM session_skill_attachments WHERE session_id = ?1")
            .bind(request.session_id.0.to_string())
            .execute(&mut *tx)
            .await?;
        for attachment in &request.replacement.active_attachments {
            insert_attachment_tx(&mut tx, &request.session_id, attachment).await?;
        }
        tx.commit().await?;
        Ok(CompareAndSwapSessionSkillStateOutcome::Applied(
            request.replacement,
        ))
    }
}

#[async_trait]
impl SessionSkillConfirmationStorePort for SqliteRuntimeStateStore {
    async fn confirm_session_skill_attachment(
        &self,
        request: ConfirmSessionSkillAttachmentRequest,
    ) -> Result<ConfirmSessionSkillAttachmentOutcome> {
        validate_confirmation_request(&request)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let Some(current_proposal) =
            load_proposal_tx(&mut tx, &request.session_id, &request.proposal_id).await?
        else {
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalNotFound);
        };

        if current_proposal.status == SkillAttachmentProposalStatus::Accepted {
            let current_state = load_state_tx(&mut tx, &request.session_id).await?;
            if let Some(state) = current_state.as_ref() {
                let idempotent = state.active_attachments.iter().any(|attachment| {
                    attachment.proposal_id.as_ref() == Some(&request.proposal_id)
                        && attachment
                            .skill_identity
                            .same_binding(&request.attachment.skill_identity)
                });
                if idempotent {
                    tx.commit().await?;
                    return Ok(ConfirmSessionSkillAttachmentOutcome::Idempotent {
                        proposal: current_proposal,
                        state: state.clone(),
                    });
                }
            }
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalConflict {
                current: current_proposal,
            });
        }
        if current_proposal.status != request.expected_proposal_status {
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalConflict {
                current: current_proposal,
            });
        }

        let current_state = load_state_tx(&mut tx, &request.session_id).await?;
        let current_revision = current_state.as_ref().map_or(0, |state| state.revision);
        if current_revision != request.expected_state_revision {
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::StateConflict {
                current: current_state,
            });
        }

        let affected = update_proposal_tx(
            &mut tx,
            &request.accepted_proposal,
            request.expected_proposal_status,
        )
        .await?;
        if affected != 1 {
            let current = load_proposal_tx(&mut tx, &request.session_id, &request.proposal_id)
                .await?
                .ok_or_else(|| anyhow!("proposal disappeared during confirmation"))?;
            tx.rollback().await?;
            return Ok(ConfirmSessionSkillAttachmentOutcome::ProposalConflict { current });
        }

        replace_state_tx(
            &mut tx,
            &request.session_id,
            request.expected_state_revision,
            &request.replacement_state,
        )
        .await?;
        tx.commit().await?;
        Ok(ConfirmSessionSkillAttachmentOutcome::Applied {
            proposal: request.accepted_proposal,
            state: request.replacement_state,
        })
    }
}

#[async_trait]
impl SessionSkillOperationsStorePort for SqliteRuntimeStateStore {
    async fn inspect_session_skill_store(
        &self,
        now: time::OffsetDateTime,
    ) -> Result<SessionSkillStoreCounts> {
        let proposal = sqlx::query(
            r#"
            SELECT
                COUNT(*) AS proposal_count,
                COALESCE(SUM(CASE WHEN status = 'pending' THEN 1 ELSE 0 END), 0) AS pending_count,
                COALESCE(SUM(CASE WHEN status = 'pending' AND expires_at <= ?1 THEN 1 ELSE 0 END), 0) AS expired_pending_count,
                COALESCE(SUM(CASE WHEN status = 'accepted' THEN 1 ELSE 0 END), 0) AS accepted_count,
                COALESCE(SUM(CASE WHEN status = 'rejected' THEN 1 ELSE 0 END), 0) AS rejected_count,
                COALESCE(SUM(CASE WHEN status = 'expired' THEN 1 ELSE 0 END), 0) AS expired_count,
                COALESCE(SUM(CASE WHEN status = 'stale' THEN 1 ELSE 0 END), 0) AS stale_count,
                COALESCE(SUM(CASE WHEN status = 'superseded' THEN 1 ELSE 0 END), 0) AS superseded_count
            FROM skill_attachment_proposals
            "#,
        )
        .bind(format_timestamp(now)?)
        .fetch_one(&self.read_pool)
        .await?;
        let state = sqlx::query(
            r#"
            SELECT
                (SELECT COUNT(*) FROM session_skill_states) AS session_state_count,
                (SELECT COUNT(*) FROM session_skill_attachments) AS active_attachment_count
            "#,
        )
        .fetch_one(&self.read_pool)
        .await?;
        Ok(SessionSkillStoreCounts {
            proposal_count: checked_count(&proposal, "proposal_count")?,
            pending_count: checked_count(&proposal, "pending_count")?,
            expired_pending_count: checked_count(&proposal, "expired_pending_count")?,
            accepted_count: checked_count(&proposal, "accepted_count")?,
            rejected_count: checked_count(&proposal, "rejected_count")?,
            expired_count: checked_count(&proposal, "expired_count")?,
            stale_count: checked_count(&proposal, "stale_count")?,
            superseded_count: checked_count(&proposal, "superseded_count")?,
            session_state_count: checked_count(&state, "session_state_count")?,
            active_attachment_count: checked_count(&state, "active_attachment_count")?,
        })
    }

    async fn cleanup_session_skill_proposals(
        &self,
        request: CleanupSessionSkillProposalsRequest,
    ) -> Result<CleanupSessionSkillProposalsOutcome> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query(
            r#"
            SELECT proposal_id, session_id, stable_skill_name, content_identity_json,
                   content_identity_digest, attachment_decision_digest, budget_projection_json,
                   reason_codes_json, status, created_at, expires_at, resolved_at,
                   resolution_source
            FROM skill_attachment_proposals
            WHERE status = 'pending' AND expires_at <= ?1
            ORDER BY expires_at ASC, proposal_id ASC
            LIMIT ?2
            "#,
        )
        .bind(format_timestamp(request.now)?)
        .bind(i64::from(request.limit))
        .fetch_all(&mut *tx)
        .await?;
        let mut expired = Vec::with_capacity(rows.len());
        for row in rows {
            let pending = map_proposal_row(row)?;
            let replacement = pending.transition(
                SkillAttachmentProposalStatus::Expired,
                request.now,
                SkillAttachmentResolutionSource::ServiceExpiry,
                vec![SessionSkillReasonCode::ProposalExpired],
            )?;
            let affected = update_proposal_tx(
                &mut tx,
                &replacement,
                SkillAttachmentProposalStatus::Pending,
            )
            .await?;
            if affected != 1 {
                return Err(anyhow!("expired proposal changed during cleanup"));
            }
            expired.push(CleanupSessionSkillProposalEvent {
                session_id: replacement.session_id,
                proposal_id: replacement.proposal_id,
                status: replacement.status,
            });
        }

        let remaining = request.limit.saturating_sub(expired.len() as u32);
        let referenced = sqlx::query(
            r#"
            SELECT COUNT(*) AS count
            FROM skill_attachment_proposals proposal
            WHERE proposal.status != 'pending'
              AND proposal.resolved_at <= ?1
              AND EXISTS (
                  SELECT 1 FROM session_skill_attachments attachment
                  WHERE attachment.session_id = proposal.session_id
                    AND attachment.proposal_id = proposal.proposal_id
              )
            "#,
        )
        .bind(format_timestamp(request.terminal_retention_cutoff)?)
        .fetch_one(&mut *tx)
        .await?;
        let skipped_referenced_count = checked_count(&referenced, "count")?;

        let terminal_rows = if remaining == 0 {
            Vec::new()
        } else {
            sqlx::query(
                r#"
                SELECT proposal.proposal_id, proposal.session_id
                FROM skill_attachment_proposals proposal
                WHERE proposal.status != 'pending'
                  AND proposal.resolved_at <= ?1
                  AND NOT EXISTS (
                      SELECT 1 FROM session_skill_attachments attachment
                      WHERE attachment.session_id = proposal.session_id
                        AND attachment.proposal_id = proposal.proposal_id
                  )
                ORDER BY proposal.resolved_at ASC, proposal.proposal_id ASC
                LIMIT ?2
                "#,
            )
            .bind(format_timestamp(request.terminal_retention_cutoff)?)
            .bind(i64::from(remaining))
            .fetch_all(&mut *tx)
            .await?
        };
        for row in &terminal_rows {
            sqlx::query(
                "DELETE FROM skill_attachment_proposals WHERE proposal_id = ?1 AND session_id = ?2",
            )
            .bind(row.get::<&str, _>("proposal_id"))
            .bind(row.get::<&str, _>("session_id"))
            .execute(&mut *tx)
            .await?;
        }
        let deleted_terminal_count = u32::try_from(terminal_rows.len())?;
        let more = sqlx::query(
            r#"
            SELECT EXISTS(
                SELECT 1 FROM skill_attachment_proposals proposal
                WHERE (proposal.status = 'pending' AND proposal.expires_at <= ?1)
                   OR (
                       proposal.status != 'pending'
                       AND proposal.resolved_at <= ?2
                       AND NOT EXISTS (
                           SELECT 1 FROM session_skill_attachments attachment
                           WHERE attachment.session_id = proposal.session_id
                             AND attachment.proposal_id = proposal.proposal_id
                       )
                   )
            ) AS has_more
            "#,
        )
        .bind(format_timestamp(request.now)?)
        .bind(format_timestamp(request.terminal_retention_cutoff)?)
        .fetch_one(&mut *tx)
        .await?
        .get::<i64, _>("has_more")
            != 0;
        tx.commit().await?;
        Ok(CleanupSessionSkillProposalsOutcome {
            expired,
            deleted_terminal_count,
            skipped_referenced_count,
            has_more: more,
        })
    }

    async fn load_session_skill_metrics(
        &self,
        query: SessionSkillMetricsQuery,
    ) -> Result<SessionSkillMetricsRollup> {
        if query.event_limit == 0
            || query.event_limit > zen_agent_ports::MAX_SESSION_SKILL_METRIC_EVENTS
        {
            return Err(anyhow!("session skill metric event limit is out of bounds"));
        }
        if query.window_started_at > query.generated_at {
            return Err(anyhow!("session skill metric window is invalid"));
        }
        let rows = sqlx::query(
            r#"
            SELECT event_kind, payload_json
            FROM runtime_events
            WHERE recorded_at >= ?1 AND recorded_at <= ?2
              AND event_kind IN (
                  'SkillRecommendationViewed', 'SkillPreviewed', 'SkillAttachmentProposed',
                  'SkillAttachmentConfirmed', 'SkillAttachmentRejected',
                  'SkillAttachmentProposalExpired', 'SkillAttachmentProposalStale',
                  'SessionSkillAttached', 'SessionSkillDetached', 'SkillContextAttached',
                  'SkillContextSkipped', 'SessionSkillStateRestored', 'SkillPromptIndexMeasured'
              )
            ORDER BY recorded_at DESC, session_id ASC, sequence_no DESC, event_id DESC
            LIMIT ?3
            "#,
        )
        .bind(format_timestamp(query.window_started_at)?)
        .bind(format_timestamp(query.generated_at)?)
        .bind(i64::from(query.event_limit) + 1)
        .fetch_all(&self.read_pool)
        .await?;
        let truncated_by_events = rows.len() > query.event_limit as usize;
        let mut rollup = empty_metrics_rollup(&query);
        let mut reasons = BTreeMap::<String, u32>::new();
        for row in rows.into_iter().take(query.event_limit as usize) {
            rollup.inspected_event_count = rollup.inspected_event_count.saturating_add(1);
            let kind = row.get::<&str, _>("event_kind");
            let payload =
                match serde_json::from_str::<serde_json::Value>(row.get::<&str, _>("payload_json"))
                {
                    Ok(payload) if payload.is_object() => payload,
                    _ => {
                        rollup.decode_failure_count = rollup.decode_failure_count.saturating_add(1);
                        continue;
                    }
                };
            aggregate_metric_event(&mut rollup, &mut reasons, kind, &payload);
        }
        let truncated_by_reasons = reasons.len() > MAX_SESSION_SKILL_REASON_BUCKETS;
        rollup.reason_histogram = reasons
            .into_iter()
            .take(MAX_SESSION_SKILL_REASON_BUCKETS)
            .map(|(reason_code, count)| SessionSkillMetricReasonCount { reason_code, count })
            .collect();
        rollup.truncated = truncated_by_events || truncated_by_reasons;
        Ok(rollup)
    }
}

fn checked_count(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<u32> {
    Ok(u32::try_from(row.get::<i64, _>(column))?)
}

fn empty_metrics_rollup(query: &SessionSkillMetricsQuery) -> SessionSkillMetricsRollup {
    SessionSkillMetricsRollup {
        window_started_at: query.window_started_at,
        generated_at: query.generated_at,
        recommendation_viewed_count: 0,
        previewed_count: 0,
        proposed_count: 0,
        confirmed_count: 0,
        rejected_count: 0,
        expired_count: 0,
        stale_count: 0,
        direct_attach_count: 0,
        proposal_attach_count: 0,
        detach_count: 0,
        restored_active_session_count: 0,
        legacy_override_count: 0,
        stale_attachment_skip_count: 0,
        preview_output_bytes: 0,
        prompt_index_bytes: 0,
        reason_histogram: Vec::new(),
        inspected_event_count: 0,
        decode_failure_count: 0,
        truncated: false,
    }
}

fn aggregate_metric_event(
    rollup: &mut SessionSkillMetricsRollup,
    reasons: &mut BTreeMap<String, u32>,
    kind: &str,
    payload: &serde_json::Value,
) {
    match kind {
        "SkillRecommendationViewed" => rollup.recommendation_viewed_count += 1,
        "SkillPreviewed" => {
            rollup.previewed_count += 1;
            rollup.preview_output_bytes = rollup.preview_output_bytes.saturating_add(
                payload
                    .get("preview_output_bytes")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            );
        }
        "SkillAttachmentProposed" => rollup.proposed_count += 1,
        "SkillAttachmentConfirmed" => rollup.confirmed_count += 1,
        "SkillAttachmentRejected" => rollup.rejected_count += 1,
        "SkillAttachmentProposalExpired" => rollup.expired_count += 1,
        "SkillAttachmentProposalStale" => rollup.stale_count += 1,
        "SessionSkillAttached" => {
            if payload
                .get("proposal_id")
                .is_some_and(|value| !value.is_null())
            {
                rollup.proposal_attach_count += 1;
            } else {
                rollup.direct_attach_count += 1;
            }
        }
        "SessionSkillDetached" => rollup.detach_count += 1,
        "SessionSkillStateRestored" => rollup.restored_active_session_count += 1,
        "SkillContextAttached" => {
            if payload.get("source").and_then(serde_json::Value::as_str)
                == Some("legacy_turn_override")
            {
                rollup.legacy_override_count += 1;
            }
        }
        "SkillContextSkipped" => {
            if payload
                .get("reason_code")
                .and_then(serde_json::Value::as_str)
                == Some("skill.session.attachment_stale")
            {
                rollup.stale_attachment_skip_count += 1;
            }
        }
        "SkillPromptIndexMeasured" => {
            rollup.prompt_index_bytes = rollup.prompt_index_bytes.saturating_add(
                payload
                    .get("rendered_bytes")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            );
        }
        _ => {}
    }
    if let Some(reason_code) = payload
        .get("reason_code")
        .and_then(serde_json::Value::as_str)
    {
        record_metric_reason(reasons, reason_code);
    }
    if let Some(reason_codes) = payload
        .get("reason_codes")
        .and_then(serde_json::Value::as_array)
    {
        for reason_code in reason_codes.iter().filter_map(serde_json::Value::as_str) {
            record_metric_reason(reasons, reason_code);
        }
    }
}

fn record_metric_reason(reasons: &mut BTreeMap<String, u32>, value: &str) {
    let Ok(reason) = serde_json::from_value::<SessionSkillReasonCode>(serde_json::Value::String(
        value.to_owned(),
    )) else {
        return;
    };
    if !reason.is_known() {
        return;
    }
    let count = reasons.entry(reason.as_str().to_owned()).or_default();
    *count = count.saturating_add(1);
}

async fn insert_proposal_tx(
    tx: &mut Transaction<'_, Sqlite>,
    proposal: &SkillAttachmentProposal,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO skill_attachment_proposals (
            proposal_id, session_id, stable_skill_name, content_identity_json,
            content_identity_digest, attachment_decision_digest, budget_projection_json,
            reason_codes_json, status, created_at, expires_at, resolved_at, resolution_source
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
        "#,
    )
    .bind(proposal.proposal_id.0.to_string())
    .bind(proposal.session_id.0.to_string())
    .bind(proposal.skill_identity.stable_skill_name.as_str())
    .bind(serde_json::to_string(&proposal.skill_identity)?)
    .bind(proposal.skill_identity.binding_digest())
    .bind(proposal.attachment_decision_digest.as_str())
    .bind(serde_json::to_string(&proposal.budget_projection)?)
    .bind(serde_json::to_string(&proposal.reason_codes)?)
    .bind(proposal.status.as_str())
    .bind(format_timestamp(proposal.created_at)?)
    .bind(format_timestamp(proposal.expires_at)?)
    .bind(proposal.resolved_at.map(format_timestamp).transpose()?)
    .bind(
        proposal
            .resolution_source
            .as_ref()
            .map(|source| source.as_str()),
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn update_proposal_tx(
    tx: &mut Transaction<'_, Sqlite>,
    proposal: &SkillAttachmentProposal,
    expected_status: SkillAttachmentProposalStatus,
) -> Result<u64> {
    Ok(sqlx::query(
        r#"
        UPDATE skill_attachment_proposals
        SET reason_codes_json = ?4, status = ?5, resolved_at = ?6, resolution_source = ?7
        WHERE proposal_id = ?1 AND session_id = ?2 AND status = ?3
        "#,
    )
    .bind(proposal.proposal_id.0.to_string())
    .bind(proposal.session_id.0.to_string())
    .bind(expected_status.as_str())
    .bind(serde_json::to_string(&proposal.reason_codes)?)
    .bind(proposal.status.as_str())
    .bind(proposal.resolved_at.map(format_timestamp).transpose()?)
    .bind(
        proposal
            .resolution_source
            .as_ref()
            .map(|source| source.as_str()),
    )
    .execute(&mut **tx)
    .await?
    .rows_affected())
}

async fn load_pending_proposals_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
) -> Result<Vec<SkillAttachmentProposal>> {
    let rows = sqlx::query(
        r#"
        SELECT proposal_id, session_id, stable_skill_name, content_identity_json,
               content_identity_digest, attachment_decision_digest, budget_projection_json,
               reason_codes_json, status, created_at, expires_at, resolved_at,
               resolution_source
        FROM skill_attachment_proposals
        WHERE session_id = ?1 AND status = 'pending'
        ORDER BY created_at ASC, proposal_id ASC
        "#,
    )
    .bind(session_id.0.to_string())
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter().map(map_proposal_row).collect()
}

async fn load_proposal_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
    proposal_id: &SkillAttachmentProposalId,
) -> Result<Option<SkillAttachmentProposal>> {
    let row = sqlx::query(
        r#"
        SELECT proposal_id, session_id, stable_skill_name, content_identity_json,
               content_identity_digest, attachment_decision_digest, budget_projection_json,
               reason_codes_json, status, created_at, expires_at, resolved_at,
               resolution_source
        FROM skill_attachment_proposals
        WHERE session_id = ?1 AND proposal_id = ?2
        "#,
    )
    .bind(session_id.0.to_string())
    .bind(proposal_id.0.to_string())
    .fetch_optional(&mut **tx)
    .await?;
    row.map(map_proposal_row).transpose()
}

fn map_proposal_row(row: sqlx::sqlite::SqliteRow) -> Result<SkillAttachmentProposal> {
    let identity: SkillAttachmentContentIdentity =
        serde_json::from_str(row.get::<&str, _>("content_identity_json"))?;
    identity.validate_service_value()?;
    let persisted_digest = row.get::<&str, _>("content_identity_digest");
    if identity.binding_digest() != persisted_digest {
        return Err(anyhow!("persisted skill content identity digest mismatch"));
    }
    let stable_name = row.get::<&str, _>("stable_skill_name");
    if identity.stable_skill_name.as_str() != stable_name {
        return Err(anyhow!("persisted stable skill name mismatch"));
    }
    SkillAttachmentProposal::from_persisted_parts(
        SkillAttachmentProposalId(Uuid::parse_str(row.get::<&str, _>("proposal_id"))?),
        SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        identity,
        SessionSkillIdentityValue::new(row.get::<&str, _>("attachment_decision_digest"))?,
        serde_json::from_str::<SkillAttachmentBudgetProjection>(
            row.get::<&str, _>("budget_projection_json"),
        )?,
        serde_json::from_str::<Vec<SessionSkillReasonCode>>(
            row.get::<&str, _>("reason_codes_json"),
        )?,
        parse_string_code(row.get::<&str, _>("status"))?,
        parse_timestamp(row.get::<&str, _>("created_at"))?,
        parse_timestamp(row.get::<&str, _>("expires_at"))?,
        row.try_get::<Option<String>, _>("resolved_at")?
            .map(|value| parse_timestamp(&value))
            .transpose()?,
        row.try_get::<Option<String>, _>("resolution_source")?
            .map(|value| parse_string_code(&value))
            .transpose()?,
    )
}

async fn load_state_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
) -> Result<Option<SessionSkillState>> {
    let row = sqlx::query(
        "SELECT session_id, revision, updated_at, active_stage FROM session_skill_states WHERE session_id = ?1",
    )
    .bind(session_id.0.to_string())
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let attachments = load_attachments_tx(tx, session_id).await?;
    map_state_row(row, attachments).map(Some)
}

fn map_state_row(
    row: sqlx::sqlite::SqliteRow,
    attachments: Vec<SessionSkillAttachment>,
) -> Result<SessionSkillState> {
    let revision = row.get::<i64, _>("revision");
    if revision < 0 {
        return Err(anyhow!("persisted session skill revision is negative"));
    }
    let active_stage = row.try_get::<Option<String>, _>("active_stage")?;
    SessionSkillState::from_persisted_parts_with_stage(
        SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        revision as u64,
        attachments,
        active_stage,
        parse_timestamp(row.get::<&str, _>("updated_at"))?,
    )
}

async fn load_attachments_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
) -> Result<Vec<SessionSkillAttachment>> {
    let rows = sqlx::query(
        r#"
        SELECT stable_skill_name, content_identity_json, content_identity_digest,
               proposal_id, attached_by, attached_at
        FROM session_skill_attachments
        WHERE session_id = ?1
        ORDER BY stable_skill_name ASC
        "#,
    )
    .bind(session_id.0.to_string())
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter().map(map_attachment_row).collect()
}

fn map_attachment_row(row: sqlx::sqlite::SqliteRow) -> Result<SessionSkillAttachment> {
    let identity: SkillAttachmentContentIdentity =
        serde_json::from_str(row.get::<&str, _>("content_identity_json"))?;
    identity.validate_service_value()?;
    if identity.binding_digest() != row.get::<&str, _>("content_identity_digest") {
        return Err(anyhow!("persisted attachment identity digest mismatch"));
    }
    if identity.stable_skill_name.as_str() != row.get::<&str, _>("stable_skill_name") {
        return Err(anyhow!("persisted attachment stable name mismatch"));
    }
    Ok(SessionSkillAttachment {
        skill_identity: identity,
        proposal_id: row
            .try_get::<Option<String>, _>("proposal_id")?
            .map(|value| Uuid::parse_str(&value).map(SkillAttachmentProposalId))
            .transpose()?,
        attached_by: parse_string_code(row.get::<&str, _>("attached_by"))?,
        attached_at: parse_timestamp(row.get::<&str, _>("attached_at"))?,
    })
}

async fn insert_attachment_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
    attachment: &SessionSkillAttachment,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO session_skill_attachments (
            session_id, stable_skill_name, content_identity_json, content_identity_digest,
            proposal_id, attached_by, attached_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        "#,
    )
    .bind(session_id.0.to_string())
    .bind(attachment.skill_identity.stable_skill_name.as_str())
    .bind(serde_json::to_string(&attachment.skill_identity)?)
    .bind(attachment.skill_identity.binding_digest())
    .bind(
        attachment
            .proposal_id
            .as_ref()
            .map(|proposal_id| proposal_id.0.to_string()),
    )
    .bind(attachment.attached_by.as_str())
    .bind(format_timestamp(attachment.attached_at)?)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn replace_state_tx(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &SessionId,
    expected_revision: u64,
    replacement: &SessionSkillState,
) -> Result<()> {
    let next_revision = i64::try_from(replacement.revision)?;
    if expected_revision == 0 && load_state_tx(tx, session_id).await?.is_none() {
        sqlx::query(
            "INSERT INTO session_skill_states (session_id, revision, updated_at, active_stage) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(session_id.0.to_string())
        .bind(next_revision)
        .bind(format_timestamp(replacement.updated_at)?)
        .bind(replacement.active_stage.as_deref())
        .execute(&mut **tx)
        .await?;
    } else {
        let affected = sqlx::query(
            "UPDATE session_skill_states SET revision = ?3, updated_at = ?4, active_stage = ?5 WHERE session_id = ?1 AND revision = ?2",
        )
        .bind(session_id.0.to_string())
        .bind(i64::try_from(expected_revision)?)
        .bind(next_revision)
        .bind(format_timestamp(replacement.updated_at)?)
        .bind(replacement.active_stage.as_deref())
        .execute(&mut **tx)
        .await?
        .rows_affected();
        if affected != 1 {
            return Err(anyhow!("session skill state changed during confirmation"));
        }
    }

    sqlx::query("DELETE FROM session_skill_attachments WHERE session_id = ?1")
        .bind(session_id.0.to_string())
        .execute(&mut **tx)
        .await?;
    for attachment in &replacement.active_attachments {
        insert_attachment_tx(tx, session_id, attachment).await?;
    }
    Ok(())
}

fn validate_resolution_request(request: &ResolveSkillProposalRequest) -> Result<()> {
    if request.replacement.proposal_id != request.proposal_id
        || request.replacement.session_id != request.session_id
    {
        return Err(anyhow!("proposal resolution identity mismatch"));
    }
    Ok(())
}

fn validate_state_replacement(request: &CompareAndSwapSessionSkillStateRequest) -> Result<()> {
    if request.replacement.session_id != request.session_id {
        return Err(anyhow!("session skill replacement session mismatch"));
    }
    if request.replacement.revision != request.expected_revision.saturating_add(1) {
        return Err(anyhow!(
            "session skill replacement revision must increment by one"
        ));
    }
    if request.replacement.active_attachments.len() > MAX_ACTIVE_SESSION_SKILLS {
        return Err(anyhow!("session skill replacement exceeds active limit"));
    }
    Ok(())
}

fn validate_confirmation_request(request: &ConfirmSessionSkillAttachmentRequest) -> Result<()> {
    if request.accepted_proposal.session_id != request.session_id
        || request.accepted_proposal.proposal_id != request.proposal_id
    {
        return Err(anyhow!("proposal confirmation identity mismatch"));
    }
    if request.expected_proposal_status != SkillAttachmentProposalStatus::Pending
        || request.accepted_proposal.status != SkillAttachmentProposalStatus::Accepted
    {
        return Err(anyhow!(
            "proposal confirmation requires pending to accepted"
        ));
    }
    if request.attachment.proposal_id.as_ref() != Some(&request.proposal_id)
        || !request
            .attachment
            .skill_identity
            .same_binding(&request.accepted_proposal.skill_identity)
    {
        return Err(anyhow!("proposal confirmation attachment mismatch"));
    }
    if request.replacement_state.session_id != request.session_id
        || request.replacement_state.revision != request.expected_state_revision.saturating_add(1)
    {
        return Err(anyhow!("proposal confirmation state mismatch"));
    }
    let matching = request
        .replacement_state
        .active_attachments
        .iter()
        .filter(|attachment| {
            attachment.skill_identity.stable_skill_name
                == request.attachment.skill_identity.stable_skill_name
        })
        .collect::<Vec<_>>();
    if matching.len() != 1 || *matching[0] != request.attachment {
        return Err(anyhow!(
            "proposal confirmation replacement omits attachment"
        ));
    }
    if request.replacement_state.active_attachments.len() > MAX_ACTIVE_SESSION_SKILLS {
        return Err(anyhow!("proposal confirmation exceeds active limit"));
    }
    Ok(())
}

fn parse_string_code<T>(value: &str) -> Result<T>
where
    T: DeserializeOwned,
{
    Ok(serde_json::from_value(serde_json::Value::String(
        value.to_owned(),
    ))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;

    #[tokio::test]
    async fn session_skill_state_persists_active_stage_and_migrates_legacy_rows() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}",
            dir.path()
                .join("skill-state-v0305.db")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        sqlx::query("ALTER TABLE session_skill_states DROP COLUMN active_stage")
            .execute(&store.pool)
            .await?;
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let timestamp = format_timestamp(now)?;
        sqlx::query(
            "INSERT INTO sessions (session_id, owner_id, workspace_id, lifecycle_state, created_at, updated_at) VALUES (?1, ?2, ?3, 'active', ?4, ?5)",
        )
        .bind(session_id.0.to_string())
        .bind(zen_agent_domain::UserId::local_single_user().0.to_string())
        .bind("default")
        .bind(&timestamp)
        .bind(&timestamp)
        .execute(&store.pool)
        .await?;
        sqlx::query(
            "INSERT INTO session_skill_states (session_id, revision, updated_at) VALUES (?1, 0, ?2)",
        )
        .bind(session_id.0.to_string())
        .bind(&timestamp)
        .execute(&store.pool)
        .await?;
        drop(store);

        let reopened = SqliteRuntimeStateStore::connect(&url).await?;
        let legacy = reopened
            .get_session_skill_state(&session_id)
            .await?
            .expect("legacy state");
        assert_eq!(legacy.active_stage, None);

        let replacement = SessionSkillState::try_from_parts_with_stage(
            session_id.clone(),
            1,
            Vec::new(),
            Some("review".to_owned()),
            now,
        )?;
        let outcome = reopened
            .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
                session_id: session_id.clone(),
                expected_revision: 0,
                replacement,
            })
            .await?;
        assert!(matches!(
            outcome,
            CompareAndSwapSessionSkillStateOutcome::Applied(_)
        ));
        let loaded = reopened
            .get_session_skill_state(&session_id)
            .await?
            .expect("updated state");
        assert_eq!(loaded.active_stage.as_deref(), Some("review"));

        let cleared = SessionSkillState::try_from_parts_with_stage(
            session_id.clone(),
            2,
            Vec::new(),
            None,
            now,
        )?;
        let outcome = reopened
            .compare_and_swap_session_skill_state(CompareAndSwapSessionSkillStateRequest {
                session_id: session_id.clone(),
                expected_revision: 1,
                replacement: cleared,
            })
            .await?;
        assert!(matches!(
            outcome,
            CompareAndSwapSessionSkillStateOutcome::Applied(_)
        ));
        let cleared_loaded = reopened
            .get_session_skill_state(&session_id)
            .await?
            .expect("cleared state");
        assert_eq!(cleared_loaded.active_stage, None);
        Ok(())
    }
}
