use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, SessionId, TaskId,
};
use zen_agent_ports::ApprovalRequestStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ApprovalRequestStorePort for SqliteRuntimeStateStore {
    async fn create_approval_request(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord> {
        sqlx::query(
            r#"
            INSERT INTO approval_requests (
                approval_request_id,
                task_id,
                session_id,
                requested_action,
                reason,
                approval_state,
                resolution_note,
                created_at,
                updated_at,
                resolved_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            "#,
        )
        .bind(approval.approval_request_id.0.to_string())
        .bind(approval.task_id.0.to_string())
        .bind(approval.session_id.0.to_string())
        .bind(approval.requested_action.clone())
        .bind(approval.reason.clone())
        .bind(approval.approval_state.as_str())
        .bind(approval.resolution_note.clone())
        .bind(format_timestamp(approval.created_at)?)
        .bind(format_timestamp(approval.updated_at)?)
        .bind(approval.resolved_at.map(format_timestamp).transpose()?)
        .execute(&self.pool)
        .await?;

        Ok(approval)
    }

    async fn get_approval_request(
        &self,
        approval_request_id: &ApprovalRequestId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        let row = sqlx::query(
            r#"
            SELECT approval_request_id, task_id, session_id, requested_action, reason, approval_state, resolution_note, created_at, updated_at, resolved_at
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
        sqlx::query(
            r#"
            UPDATE approval_requests
            SET requested_action = ?2,
                reason = ?3,
                approval_state = ?4,
                resolution_note = ?5,
                updated_at = ?6,
                resolved_at = ?7
            WHERE approval_request_id = ?1
            "#,
        )
        .bind(approval.approval_request_id.0.to_string())
        .bind(approval.requested_action.clone())
        .bind(approval.reason.clone())
        .bind(approval.approval_state.as_str())
        .bind(approval.resolution_note.clone())
        .bind(format_timestamp(approval.updated_at)?)
        .bind(approval.resolved_at.map(format_timestamp).transpose()?)
        .execute(&self.pool)
        .await?;

        Ok(approval)
    }

    async fn get_latest_approval_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        let row = sqlx::query(
            r#"
            SELECT approval_request_id, task_id, session_id, requested_action, reason, approval_state, resolution_note, created_at, updated_at, resolved_at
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
            SELECT approval_request_id, task_id, session_id, requested_action, reason, approval_state, resolution_note, created_at, updated_at, resolved_at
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
}

fn map_approval_request_row(row: sqlx::sqlite::SqliteRow) -> Result<ApprovalRequestRecord> {
    Ok(ApprovalRequestRecord {
        approval_request_id: ApprovalRequestId(Uuid::parse_str(
            row.get::<&str, _>("approval_request_id"),
        )?),
        task_id: zen_agent_domain::TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        requested_action: row.get("requested_action"),
        reason: row.get("reason"),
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

pub(crate) fn parse_approval_request_state(value: &str) -> Result<ApprovalRequestState> {
    match value {
        "PENDING" => Ok(ApprovalRequestState::Pending),
        "APPROVED" => Ok(ApprovalRequestState::Approved),
        "DENIED" => Ok(ApprovalRequestState::Denied),
        _ => Err(anyhow!("unknown approval_state: {value}")),
    }
}
