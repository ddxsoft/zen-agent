use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, ApprovalSafetyContext,
    ApprovalSource, McpApprovalBindingDigest, McpApprovalConsumeOutcome,
    RememberedApprovalDecision, SessionId, TaskId,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, ApprovalResolutionAttempt, LegacyApprovalHistoryReader,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ApprovalRequestStorePort for SqliteRuntimeStateStore {
    async fn create_approval_request(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Err(anyhow!("approval.legacy_authority_inactive"));
        }
        sqlx::query(
            r#"
            INSERT INTO approval_requests (
                approval_request_id,
                task_id,
                session_id,
                requested_action,
                reason,
                safety_context_json,
                approval_pattern_key,
                operator_explanation,
                approval_state,
                resolution_note,
                created_at,
                updated_at,
                resolved_at,
                mcp_mutation,
                mcp_approval_binding_digest,
                mcp_approval_expires_at,
                tool_call_id,
                approval_source,
                expires_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
            "#,
        )
        .bind(approval.approval_request_id.0.to_string())
        .bind(approval.task_id.0.to_string())
        .bind(approval.session_id.0.to_string())
        .bind(approval.requested_action.clone())
        .bind(approval.reason.clone())
        .bind(
            approval
                .safety_context
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        )
        .bind(approval.approval_pattern_key.clone())
        .bind(approval.operator_explanation.clone())
        .bind(approval.approval_state.as_str())
        .bind(approval.resolution_note.clone())
        .bind(format_timestamp(approval.created_at)?)
        .bind(format_timestamp(approval.updated_at)?)
        .bind(approval.resolved_at.map(format_timestamp).transpose()?)
        .bind(mcp_mutation_flag(&approval.requested_action))
        .bind(mcp_action_string(
            &approval.requested_action,
            "mcp_approval_binding_digest",
        ))
        .bind(mcp_action_string(
            &approval.requested_action,
            "mcp_approval_expires_at",
        ))
        .bind(approval.tool_call_id.clone())
        .bind(approval.source.as_str())
        .bind(approval.expires_at.map(format_timestamp).transpose()?)
        .execute(&self.pool)
        .await?;

        Ok(approval)
    }

    async fn get_approval_request(
        &self,
        approval_request_id: &ApprovalRequestId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        // v0.20 keeps legacy rows visible as read-only history. All mutation
        // methods remain fenced by the authority epoch below.
        let row = sqlx::query(
            r#"
            SELECT approval_request_id, task_id, session_id, requested_action, reason, safety_context_json, approval_pattern_key, operator_explanation, approval_state, resolution_note, created_at, updated_at, resolved_at, COALESCE(tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(approval_source, ''), 'EXISTING_CLIENT') AS approval_source, expires_at
            FROM approval_requests
            WHERE approval_request_id = ?1
            "#,
        )
        .bind(approval_request_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_approval_request_row).transpose()
    }

    async fn update_approval_request(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Err(anyhow!("approval.legacy_authority_inactive"));
        }
        sqlx::query(
            r#"
            UPDATE approval_requests
            SET requested_action = ?2,
                reason = ?3,
                safety_context_json = ?4,
                approval_pattern_key = ?5,
                operator_explanation = ?6,
                approval_state = ?7,
                resolution_note = ?8,
                updated_at = ?9,
                resolved_at = ?10,
                tool_call_id = ?11,
                approval_source = ?12,
                expires_at = ?13
            WHERE approval_request_id = ?1
            "#,
        )
        .bind(approval.approval_request_id.0.to_string())
        .bind(approval.requested_action.clone())
        .bind(approval.reason.clone())
        .bind(
            approval
                .safety_context
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        )
        .bind(approval.approval_pattern_key.clone())
        .bind(approval.operator_explanation.clone())
        .bind(approval.approval_state.as_str())
        .bind(approval.resolution_note.clone())
        .bind(format_timestamp(approval.updated_at)?)
        .bind(approval.resolved_at.map(format_timestamp).transpose()?)
        .bind(approval.tool_call_id.clone())
        .bind(approval.source.as_str())
        .bind(approval.expires_at.map(format_timestamp).transpose()?)
        .execute(&self.pool)
        .await?;

        Ok(approval)
    }

    async fn list_expired_pending_approvals(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Ok(Vec::new());
        }
        ensure_approval_batch_limit(limit)?;
        let rows = sqlx::query(
            r#"
            SELECT approval_request_id, task_id, session_id, requested_action, reason, safety_context_json, approval_pattern_key, operator_explanation, approval_state, resolution_note, created_at, updated_at, resolved_at, COALESCE(tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(approval_source, ''), 'EXISTING_CLIENT') AS approval_source, expires_at
            FROM approval_requests
            WHERE approval_state = 'PENDING'
              AND approval_source = 'ACP_V0150_FAIL_CLOSED'
              AND expires_at IS NOT NULL
              AND expires_at <= ?1
            ORDER BY expires_at ASC, approval_request_id ASC
            LIMIT ?2
            "#,
        )
        .bind(format_timestamp(now)?)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_approval_request_row).collect()
    }

    async fn list_fail_closed_denied_approvals_needing_completion(
        &self,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Ok(Vec::new());
        }
        ensure_approval_batch_limit(limit)?;
        let rows = sqlx::query(
            r#"
            SELECT a.approval_request_id, a.task_id, a.session_id, a.requested_action, a.reason, a.safety_context_json, a.approval_pattern_key, a.operator_explanation, a.approval_state, a.resolution_note, a.created_at, a.updated_at, a.resolved_at, COALESCE(a.tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(a.approval_source, ''), 'EXISTING_CLIENT') AS approval_source, a.expires_at
            FROM approval_requests a
            INNER JOIN tasks t ON t.task_id = a.task_id
            WHERE a.approval_state = 'DENIED'
              AND a.approval_source = 'ACP_V0150_FAIL_CLOSED'
              AND t.lifecycle_state = 'WAITING_APPROVAL'
            ORDER BY a.resolved_at ASC, a.approval_request_id ASC
            LIMIT ?1
            "#,
        )
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_approval_request_row).collect()
    }

    async fn list_legacy_inactive_denied_approvals_needing_completion(
        &self,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>> {
        // Not epoch-gated: these rows are already DENIED by migration. Reading
        // them only lets reconciliation terminate the still-waiting task.
        ensure_approval_batch_limit(limit)?;
        let rows = sqlx::query(
            r#"
            SELECT a.approval_request_id, a.task_id, a.session_id, a.requested_action, a.reason, a.safety_context_json, a.approval_pattern_key, a.operator_explanation, a.approval_state, a.resolution_note, a.created_at, a.updated_at, a.resolved_at, COALESCE(a.tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(a.approval_source, ''), 'EXISTING_CLIENT') AS approval_source, a.expires_at
            FROM approval_requests a
            INNER JOIN tasks t ON t.task_id = a.task_id
            WHERE a.approval_state = 'DENIED'
              AND a.resolution_note = 'v0200_legacy_inactive'
              AND t.lifecycle_state = 'WAITING_APPROVAL'
            ORDER BY a.updated_at ASC, a.approval_request_id ASC
            LIMIT ?1
            "#,
        )
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_approval_request_row).collect()
    }

    async fn resolve_pending_approval(
        &self,
        approval_request_id: &ApprovalRequestId,
        decision: ApprovalRequestState,
        note: &str,
        now: time::OffsetDateTime,
    ) -> Result<ApprovalResolutionAttempt> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Err(anyhow!("approval.legacy_authority_inactive"));
        }
        if decision == ApprovalRequestState::Pending {
            return Err(anyhow!("approval decision must be terminal"));
        }
        let now_text = format_timestamp(now)?;
        let approval_request_id_text = approval_request_id.0.to_string();
        let result = if decision == ApprovalRequestState::Approved {
            sqlx::query(
                "UPDATE approval_requests SET approval_state = ?1, resolution_note = ?2, updated_at = ?3, resolved_at = ?3 WHERE approval_request_id = ?4 AND approval_state = 'PENDING' AND (expires_at IS NULL OR expires_at > ?3)",
            )
            .bind(decision.as_str())
            .bind(note)
            .bind(&now_text)
            .bind(&approval_request_id_text)
            .execute(&self.pool)
            .await?
        } else {
            sqlx::query(
                "UPDATE approval_requests SET approval_state = ?1, resolution_note = ?2, updated_at = ?3, resolved_at = ?3 WHERE approval_request_id = ?4 AND approval_state = 'PENDING'",
            )
            .bind(decision.as_str())
            .bind(note)
            .bind(&now_text)
            .bind(&approval_request_id_text)
            .execute(&self.pool)
            .await?
        };
        let current = self
            .get_approval_request(approval_request_id)
            .await?
            .ok_or_else(|| anyhow!("approval request not found"))?;
        if result.rows_affected() == 1 {
            return Ok(ApprovalResolutionAttempt::Resolved(current));
        }
        if current.approval_state == ApprovalRequestState::Pending
            && decision == ApprovalRequestState::Approved
            && current
                .expires_at
                .is_some_and(|expires_at| expires_at <= now)
        {
            return Ok(ApprovalResolutionAttempt::ExpiredPending(current));
        }
        Ok(ApprovalResolutionAttempt::AlreadyResolved(current))
    }

    async fn get_latest_approval_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        let row = sqlx::query(
            r#"
            SELECT approval_request_id, task_id, session_id, requested_action, reason, safety_context_json, approval_pattern_key, operator_explanation, approval_state, resolution_note, created_at, updated_at, resolved_at, COALESCE(tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(approval_source, ''), 'EXISTING_CLIENT') AS approval_source, expires_at
            FROM approval_requests
            WHERE task_id = ?1
            ORDER BY created_at DESC, approval_request_id DESC
            LIMIT 1
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_approval_request_row).transpose()
    }

    async fn get_latest_approval_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        let row = sqlx::query(
            r#"
            SELECT approval_request_id, task_id, session_id, requested_action, reason, safety_context_json, approval_pattern_key, operator_explanation, approval_state, resolution_note, created_at, updated_at, resolved_at, COALESCE(tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(approval_source, ''), 'EXISTING_CLIENT') AS approval_source, expires_at
            FROM approval_requests
            WHERE session_id = ?1
            ORDER BY created_at DESC, approval_request_id DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_approval_request_row).transpose()
    }

    async fn remember_approval_decision(
        &self,
        decision: RememberedApprovalDecision,
    ) -> Result<RememberedApprovalDecision> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Err(anyhow!("approval.legacy_authority_inactive"));
        }
        sqlx::query(
            r#"
            INSERT INTO remembered_approval_decisions (
                remembered_approval_id,
                profile_id,
                pattern_key,
                decision,
                note,
                created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
        )
        .bind(decision.remembered_approval_id.clone())
        .bind(decision.profile_id.clone())
        .bind(decision.pattern_key.clone())
        .bind(decision.decision.clone())
        .bind(decision.note.clone())
        .bind(format_timestamp(decision.created_at)?)
        .execute(&self.pool)
        .await?;

        Ok(decision)
    }

    async fn find_remembered_approval_decision(
        &self,
        profile_id: &str,
        pattern_key: &str,
    ) -> Result<Vec<RememberedApprovalDecision>> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            r#"
            SELECT remembered_approval_id, profile_id, pattern_key, decision, note, created_at
            FROM remembered_approval_decisions
            WHERE profile_id = ?1 AND pattern_key = ?2
            ORDER BY created_at DESC, remembered_approval_id DESC
            "#,
        )
        .bind(profile_id)
        .bind(pattern_key)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_remembered_approval_row).collect()
    }

    async fn list_remembered_approval_decisions(
        &self,
        profile_id: &str,
    ) -> Result<Vec<RememberedApprovalDecision>> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            r#"
            SELECT remembered_approval_id, profile_id, pattern_key, decision, note, created_at
            FROM remembered_approval_decisions
            WHERE profile_id = ?1
            ORDER BY created_at DESC, remembered_approval_id DESC
            "#,
        )
        .bind(profile_id)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_remembered_approval_row).collect()
    }

    async fn revoke_remembered_approval_decision(
        &self,
        profile_id: &str,
        remembered_approval_id: &str,
    ) -> Result<bool> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Ok(false);
        }
        let result = sqlx::query(
            r#"
            DELETE FROM remembered_approval_decisions
            WHERE profile_id = ?1 AND remembered_approval_id = ?2
            "#,
        )
        .bind(profile_id)
        .bind(remembered_approval_id)
        .execute(&self.pool)
        .await?;

        Ok(result.rows_affected() > 0)
    }

    async fn consume_mcp_approval_if_pending(
        &self,
        approval_request_id: &ApprovalRequestId,
        binding_digest: &McpApprovalBindingDigest,
        now: time::OffsetDateTime,
    ) -> Result<McpApprovalConsumeOutcome> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Ok(McpApprovalConsumeOutcome::NotEligible);
        }
        let now = format_timestamp(now)?;
        let result = sqlx::query(
            "UPDATE approval_requests SET mcp_approval_consumed_at = ?1, updated_at = ?1 WHERE approval_request_id = ?2 AND approval_state = 'APPROVED' AND mcp_mutation = 1 AND mcp_approval_binding_digest = ?3 AND mcp_approval_consumed_at IS NULL AND mcp_approval_expires_at > ?1",
        ).bind(&now).bind(approval_request_id.0.to_string()).bind(binding_digest.as_str())
         .execute(&self.pool).await?;
        if result.rows_affected() == 1 {
            return Ok(McpApprovalConsumeOutcome::Consumed);
        }
        let row = sqlx::query("SELECT approval_state, mcp_mutation, mcp_approval_binding_digest, mcp_approval_expires_at, mcp_approval_consumed_at FROM approval_requests WHERE approval_request_id = ?1")
            .bind(approval_request_id.0.to_string()).fetch_optional(&self.pool).await?;
        let Some(row) = row else {
            return Ok(McpApprovalConsumeOutcome::NotEligible);
        };
        if row.get::<Option<i64>, _>("mcp_mutation") != Some(1)
            || row.get::<&str, _>("approval_state") != "APPROVED"
        {
            return Ok(McpApprovalConsumeOutcome::NotEligible);
        }
        if row
            .get::<Option<String>, _>("mcp_approval_binding_digest")
            .as_deref()
            != Some(binding_digest.as_str())
        {
            return Ok(McpApprovalConsumeOutcome::BindingMismatch);
        }
        if row
            .get::<Option<String>, _>("mcp_approval_consumed_at")
            .is_some()
        {
            return Ok(McpApprovalConsumeOutcome::AlreadyConsumed);
        }
        let expired = row
            .get::<Option<String>, _>("mcp_approval_expires_at")
            .as_deref()
            .map(parse_timestamp)
            .transpose()?
            .map(|value| value <= time::OffsetDateTime::now_utc())
            .unwrap_or(true);
        Ok(if expired {
            McpApprovalConsumeOutcome::Expired
        } else {
            McpApprovalConsumeOutcome::NotEligible
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum V0200AuthorityFootprint {
    Absent,
    ActiveOrUncertain,
}

/// Read-only history over the legacy `approval_requests` table. This type has no
/// write surface and never fences out queries, so historical approvals stay
/// inspectable after the runtime authority takes over. It is a distinct type
/// (not the mutable store) so no write capability can leak through it.
#[derive(Debug, Clone)]
pub struct SqliteLegacyApprovalHistory {
    pool: sqlx::SqlitePool,
}

impl SqliteLegacyApprovalHistory {
    pub fn from_store(store: &SqliteRuntimeStateStore) -> Self {
        Self {
            pool: store.pool.clone(),
        }
    }
}

#[async_trait]
impl zen_agent_ports::RememberedApprovalRevokerPort for SqliteLegacyApprovalHistory {
    async fn revoke_remembered_approval_decision(
        &self,
        profile_id: &str,
        remembered_approval_id: &str,
    ) -> Result<bool> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Ok(false);
        }
        let result = sqlx::query(
            r#"
            DELETE FROM remembered_approval_decisions
            WHERE profile_id = ?1 AND remembered_approval_id = ?2
            "#,
        )
        .bind(profile_id)
        .bind(remembered_approval_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

#[async_trait]
impl LegacyApprovalHistoryReader for SqliteLegacyApprovalHistory {
    async fn get_approval_request(
        &self,
        approval_request_id: &ApprovalRequestId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        let row = sqlx::query(
            r#"
            SELECT approval_request_id, task_id, session_id, requested_action, reason, safety_context_json, approval_pattern_key, operator_explanation, approval_state, resolution_note, created_at, updated_at, resolved_at, COALESCE(tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(approval_source, ''), 'EXISTING_CLIENT') AS approval_source, expires_at
            FROM approval_requests
            WHERE approval_request_id = ?1
            "#,
        )
        .bind(approval_request_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_approval_request_row).transpose()
    }

    async fn get_latest_approval_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        let row = sqlx::query(
            r#"
            SELECT approval_request_id, task_id, session_id, requested_action, reason, safety_context_json, approval_pattern_key, operator_explanation, approval_state, resolution_note, created_at, updated_at, resolved_at, COALESCE(tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(approval_source, ''), 'EXISTING_CLIENT') AS approval_source, expires_at
            FROM approval_requests
            WHERE task_id = ?1
            ORDER BY updated_at DESC, approval_request_id DESC
            LIMIT 1
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_approval_request_row).transpose()
    }

    async fn get_latest_approval_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        let row = sqlx::query(
            r#"
            SELECT approval_request_id, task_id, session_id, requested_action, reason, safety_context_json, approval_pattern_key, operator_explanation, approval_state, resolution_note, created_at, updated_at, resolved_at, COALESCE(tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(approval_source, ''), 'EXISTING_CLIENT') AS approval_source, expires_at
            FROM approval_requests
            WHERE session_id = ?1
            ORDER BY updated_at DESC, approval_request_id DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_approval_request_row).transpose()
    }

    async fn list_remembered_approval_decisions(
        &self,
        profile_id: &str,
    ) -> Result<Vec<RememberedApprovalDecision>> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            r#"
            SELECT remembered_approval_id, profile_id, pattern_key, decision, note, created_at
            FROM remembered_approval_decisions
            WHERE profile_id = ?1
            ORDER BY created_at DESC, remembered_approval_id DESC
            "#,
        )
        .bind(profile_id)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_remembered_approval_row).collect()
    }
    async fn list_fail_closed_denied_approvals_needing_completion(
        &self,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>> {
        if v0200_authority_epoch_active(&self.pool).await? {
            return Ok(Vec::new());
        }
        ensure_approval_batch_limit(limit)?;
        let rows = sqlx::query(
            r#"
            SELECT a.approval_request_id, a.task_id, a.session_id, a.requested_action, a.reason, a.safety_context_json, a.approval_pattern_key, a.operator_explanation, a.approval_state, a.resolution_note, a.created_at, a.updated_at, a.resolved_at, COALESCE(a.tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(a.approval_source, ''), 'EXISTING_CLIENT') AS approval_source, a.expires_at
            FROM approval_requests a
            INNER JOIN tasks t ON t.task_id = a.task_id
            WHERE a.approval_state = 'DENIED'
              AND a.approval_source = 'ACP_V0150_FAIL_CLOSED'
              AND t.lifecycle_state = 'WAITING_APPROVAL'
            ORDER BY a.resolved_at ASC, a.approval_request_id ASC
            LIMIT ?1
            "#,
        )
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_approval_request_row).collect()
    }

    async fn list_legacy_inactive_denied_approvals_needing_completion(
        &self,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>> {
        // Not epoch-gated: these rows are already DENIED by migration. Reading
        // them only lets reconciliation terminate the still-waiting task.
        ensure_approval_batch_limit(limit)?;
        let rows = sqlx::query(
            r#"
            SELECT a.approval_request_id, a.task_id, a.session_id, a.requested_action, a.reason, a.safety_context_json, a.approval_pattern_key, a.operator_explanation, a.approval_state, a.resolution_note, a.created_at, a.updated_at, a.resolved_at, COALESCE(a.tool_call_id, '') AS tool_call_id, COALESCE(NULLIF(a.approval_source, ''), 'EXISTING_CLIENT') AS approval_source, a.expires_at
            FROM approval_requests a
            INNER JOIN tasks t ON t.task_id = a.task_id
            WHERE a.approval_state = 'DENIED'
              AND a.resolution_note = 'v0200_legacy_inactive'
              AND t.lifecycle_state = 'WAITING_APPROVAL'
            ORDER BY a.updated_at ASC, a.approval_request_id ASC
            LIMIT ?1
            "#,
        )
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_approval_request_row).collect()
    }
}

async fn v0200_authority_footprint(pool: &sqlx::SqlitePool) -> Result<V0200AuthorityFootprint> {
    let table_exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='approval_authority_metadata_v1'",
    )
    .fetch_one(pool)
    .await?;
    Ok(if table_exists == 0 {
        V0200AuthorityFootprint::Absent
    } else {
        V0200AuthorityFootprint::ActiveOrUncertain
    })
}

async fn v0200_authority_epoch_active(pool: &sqlx::SqlitePool) -> Result<bool> {
    Ok(matches!(
        v0200_authority_footprint(pool).await?,
        V0200AuthorityFootprint::ActiveOrUncertain
    ))
}

fn ensure_approval_batch_limit(limit: usize) -> Result<()> {
    if limit == 0 || limit > 100 {
        return Err(anyhow!("approval batch limit must be between 1 and 100"));
    }
    Ok(())
}

fn mcp_mutation_flag(requested_action: &str) -> Option<i64> {
    Some(
        serde_json::from_str::<serde_json::Value>(requested_action)
            .ok()
            .and_then(|value| {
                value
                    .get("mcp_mutation")
                    .and_then(|item| item.as_bool())
                    .map(|value| if value { 1 } else { 0 })
            })
            .unwrap_or(0),
    )
}

fn mcp_action_string(requested_action: &str, key: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(requested_action)
        .ok()
        .and_then(|value| {
            value
                .get(key)
                .and_then(|item| item.as_str())
                .map(ToOwned::to_owned)
        })
}

fn map_approval_request_row(row: sqlx::sqlite::SqliteRow) -> Result<ApprovalRequestRecord> {
    Ok(ApprovalRequestRecord {
        approval_request_id: ApprovalRequestId(Uuid::parse_str(
            row.get::<&str, _>("approval_request_id"),
        )?),
        task_id: zen_agent_domain::TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        tool_call_id: row.get("tool_call_id"),
        source: ApprovalSource::parse(row.get::<&str, _>("approval_source"))?,
        expires_at: row
            .get::<Option<String>, _>("expires_at")
            .as_deref()
            .map(parse_timestamp)
            .transpose()?,
        requested_action: row.get("requested_action"),
        reason: row.get("reason"),
        safety_context: row
            .get::<Option<String>, _>("safety_context_json")
            .map(|json| serde_json::from_str::<ApprovalSafetyContext>(&json))
            .transpose()?,
        approval_pattern_key: row.get("approval_pattern_key"),
        operator_explanation: row.get("operator_explanation"),
        approval_state: parse_approval_request_state(row.get::<&str, _>("approval_state"))?,
        resolution_note: row.get("resolution_note"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
        resolved_at: row
            .get::<Option<String>, _>("resolved_at")
            .as_deref()
            .map(parse_timestamp)
            .transpose()?,
    })
}

fn map_remembered_approval_row(row: sqlx::sqlite::SqliteRow) -> Result<RememberedApprovalDecision> {
    Ok(RememberedApprovalDecision {
        remembered_approval_id: row.get("remembered_approval_id"),
        profile_id: row.get("profile_id"),
        pattern_key: row.get("pattern_key"),
        decision: row.get("decision"),
        note: row.get("note"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

pub(crate) fn parse_approval_request_state(value: &str) -> Result<ApprovalRequestState> {
    match value {
        "PENDING" => Ok(ApprovalRequestState::Pending),
        "APPROVED" => Ok(ApprovalRequestState::Approved),
        "DENIED" => Ok(ApprovalRequestState::Denied),
        _ => Err(anyhow!("unknown approval_state: {value}")),
    }
}
