use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId};
use zen_agent_ports::RuntimeEventStorePort;

use super::session_store::parse_timestamp;
use super::SqliteRuntimeStateStore;

#[async_trait]
impl RuntimeEventStorePort for SqliteRuntimeStateStore {
    async fn append_event(&self, mut event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        // Sequence allocation is store-owned SSOT. Callers may pass stale
        // `events.len()+1` or a concurrent next_sequence_no; always take
        // MAX(sequence_no)+1 under a transaction so UNIQUE(session_id, sequence_no)
        // cannot fail for ordinary append races (chat after long tool/approval turns).
        let mut tx = self.pool.begin().await?;
        let max_sequence: Option<i64> = sqlx::query_scalar(
            r#"
            SELECT MAX(sequence_no)
            FROM runtime_events
            WHERE session_id = ?1
            "#,
        )
        .bind(event.session_id.0.to_string())
        .fetch_one(&mut *tx)
        .await?;
        event.sequence_no = max_sequence.unwrap_or(0).saturating_add(1);

        sqlx::query(
            r#"
            INSERT INTO runtime_events (
                event_id,
                session_id,
                sequence_no,
                event_kind,
                payload_json,
                recorded_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
        )
        .bind(event.event_id.0.to_string())
        .bind(event.session_id.0.to_string())
        .bind(event.sequence_no)
        .bind(event.event_kind.as_str())
        .bind(event.payload_json.clone())
        .bind(super::session_store::format_timestamp(event.recorded_at)?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        Ok(event)
    }

    async fn list_session_events(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT event_id, session_id, sequence_no, event_kind, payload_json, recorded_at
            FROM runtime_events
            WHERE session_id = ?1
            ORDER BY sequence_no ASC
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_event_row).collect()
    }

    async fn summarize_session_events(
        &self,
        session_id: &SessionId,
    ) -> Result<zen_agent_ports::SessionRuntimeEventSummary> {
        let row = sqlx::query(
            r#"
            SELECT
                (SELECT COUNT(*) FROM runtime_events WHERE session_id = ?1) AS event_count,
                sequence_no,
                event_kind,
                recorded_at
            FROM runtime_events
            WHERE session_id = ?1
            ORDER BY sequence_no DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else {
            return Ok(zen_agent_ports::SessionRuntimeEventSummary {
                event_count: 0,
                last_sequence_no: None,
                last_event_kind: None,
                last_recorded_at: None,
            });
        };

        Ok(zen_agent_ports::SessionRuntimeEventSummary {
            event_count: row.get::<i64, _>("event_count") as usize,
            last_sequence_no: Some(row.get("sequence_no")),
            last_event_kind: Some(row.get::<String, _>("event_kind")),
            last_recorded_at: Some(parse_timestamp(row.get::<&str, _>("recorded_at"))?),
        })
    }

    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.list_session_events_after_bounded(session_id, after_sequence_no, usize::MAX)
            .await
    }

    async fn list_session_events_after_bounded(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT event_id, session_id, sequence_no, event_kind, payload_json, recorded_at
            FROM runtime_events
            WHERE session_id = ?1 AND sequence_no > ?2
            ORDER BY sequence_no ASC
            LIMIT ?3
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(after_sequence_no)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_event_row).collect()
    }

    async fn list_session_events_by_kinds(
        &self,
        session_id: &SessionId,
        event_kinds: &[&str],
    ) -> Result<Vec<RuntimeEventRecord>> {
        if event_kinds.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = (1..=event_kinds.len())
            .map(|index| format!("?{}", index + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            r#"
            SELECT event_id, session_id, sequence_no, event_kind, payload_json, recorded_at
            FROM runtime_events
            WHERE session_id = ?1 AND event_kind IN ({placeholders})
            ORDER BY sequence_no ASC
            "#
        );
        let mut query = sqlx::query(&sql).bind(session_id.0.to_string());
        for kind in event_kinds {
            query = query.bind(*kind);
        }
        let rows = query.fetch_all(&self.pool).await?;
        rows.into_iter().map(map_event_row).collect()
    }
}

fn map_event_row(row: sqlx::sqlite::SqliteRow) -> Result<RuntimeEventRecord> {
    Ok(RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::parse_str(row.get::<&str, _>("event_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        sequence_no: row.get("sequence_no"),
        event_kind: parse_event_kind(row.get::<&str, _>("event_kind"))?,
        payload_json: row.get("payload_json"),
        recorded_at: parse_timestamp(row.get::<&str, _>("recorded_at"))?,
    })
}

fn parse_event_kind(value: &str) -> Result<RuntimeEventKind> {
    match value {
        "SessionStarted" => Ok(RuntimeEventKind::SessionStarted),
        "UserPromptSubmitted" => Ok(RuntimeEventKind::UserPromptSubmitted),
        "ChannelPromptEvidenceRecorded" => Ok(RuntimeEventKind::ChannelPromptEvidenceRecorded),
        "DraftFollowUpResumeCreated" => Ok(RuntimeEventKind::DraftFollowUpResumeCreated),
        "DraftFollowUpResumeBlocked" => Ok(RuntimeEventKind::DraftFollowUpResumeBlocked),
        "DraftFollowUpResumeApprovalEscalated" => {
            Ok(RuntimeEventKind::DraftFollowUpResumeApprovalEscalated)
        }
        "PromptGuardVerdictRecorded" => Ok(RuntimeEventKind::PromptGuardVerdictRecorded),
        "ModelCallStarted" => Ok(RuntimeEventKind::ModelCallStarted),
        "ModelCallCompleted" => Ok(RuntimeEventKind::ModelCallCompleted),
        "AssistantDelta" => Ok(RuntimeEventKind::AssistantDelta),
        "AssistantThinkingDelta" => Ok(RuntimeEventKind::AssistantThinkingDelta),
        "ProviderUsageRecorded" => Ok(RuntimeEventKind::ProviderUsageRecorded),
        "ProviderCostEstimated" => Ok(RuntimeEventKind::ProviderCostEstimated),
        "TaskStateChanged" => Ok(RuntimeEventKind::TaskStateChanged),
        "ContextSignalEmitted" => Ok(RuntimeEventKind::ContextSignalEmitted),
        "ContextFinalGuardEvaluated" => Ok(RuntimeEventKind::ContextFinalGuardEvaluated),
        "AssistantTurnCompleted" => Ok(RuntimeEventKind::AssistantTurnCompleted),
        "TurnCancelled" => Ok(RuntimeEventKind::TurnCancelled),
        "SessionInterrupted" => Ok(RuntimeEventKind::SessionInterrupted),
        "SessionResumed" => Ok(RuntimeEventKind::SessionResumed),
        "GatewayIngressReceived" => Ok(RuntimeEventKind::GatewayIngressReceived),
        "SkillContextAttached" => Ok(RuntimeEventKind::SkillContextAttached),
        "SkillContextSkipped" => Ok(RuntimeEventKind::SkillContextSkipped),
        "SkillRecommendationViewed" => Ok(RuntimeEventKind::SkillRecommendationViewed),
        "SkillPreviewed" => Ok(RuntimeEventKind::SkillPreviewed),
        "SkillAttachmentProposed" => Ok(RuntimeEventKind::SkillAttachmentProposed),
        "SkillAttachmentConfirmed" => Ok(RuntimeEventKind::SkillAttachmentConfirmed),
        "SkillAttachmentRejected" => Ok(RuntimeEventKind::SkillAttachmentRejected),
        "SkillAttachmentProposalExpired" => Ok(RuntimeEventKind::SkillAttachmentProposalExpired),
        "SkillAttachmentProposalStale" => Ok(RuntimeEventKind::SkillAttachmentProposalStale),
        "SessionSkillAttached" => Ok(RuntimeEventKind::SessionSkillAttached),
        "SessionSkillDetached" => Ok(RuntimeEventKind::SessionSkillDetached),
        "SkillPromptIndexMeasured" => Ok(RuntimeEventKind::SkillPromptIndexMeasured),
        "SessionSkillStateRestored" => Ok(RuntimeEventKind::SessionSkillStateRestored),
        "PolicyDecisionRecorded" => Ok(RuntimeEventKind::PolicyDecisionRecorded),
        "SandboxProfileSelected" => Ok(RuntimeEventKind::SandboxProfileSelected),
        "ToolCallRequested" => Ok(RuntimeEventKind::ToolCallRequested),
        "ToolCallStarted" => Ok(RuntimeEventKind::ToolCallStarted),
        "ToolCallFailed" => Ok(RuntimeEventKind::ToolCallFailed),
        "ToolCallCompleted" => Ok(RuntimeEventKind::ToolCallCompleted),
        "BudgetCharged" => Ok(RuntimeEventKind::BudgetCharged),
        "ApprovalRequired" => Ok(RuntimeEventKind::ApprovalRequired),
        "ApprovalResolved" => Ok(RuntimeEventKind::ApprovalResolved),
        "ApprovalRememberedDecisionApplied" => {
            Ok(RuntimeEventKind::ApprovalRememberedDecisionApplied)
        }
        "ApprovalRememberedDecisionRejected" => {
            Ok(RuntimeEventKind::ApprovalRememberedDecisionRejected)
        }
        "BackgroundJobScheduled" => Ok(RuntimeEventKind::BackgroundJobScheduled),
        "BackgroundJobStarted" => Ok(RuntimeEventKind::BackgroundJobStarted),
        "BackgroundJobCompleted" => Ok(RuntimeEventKind::BackgroundJobCompleted),
        "ProviderErrorClassified" => Ok(RuntimeEventKind::ProviderErrorClassified),
        "ReactiveRetryAttemptRecorded" => Ok(RuntimeEventKind::ReactiveRetryAttemptRecorded),
        "KnowledgeRetrievalCompleted" => Ok(RuntimeEventKind::KnowledgeRetrievalCompleted),
        "ModelRetryScheduled" => Ok(RuntimeEventKind::ModelRetryScheduled),
        "ProviderClientRebuilt" => Ok(RuntimeEventKind::ProviderClientRebuilt),
        "ModelFallbackSelected" => Ok(RuntimeEventKind::ModelFallbackSelected),
        "AssistantTurnInterrupted" => Ok(RuntimeEventKind::AssistantTurnInterrupted),
        "AssistantTurnFailed" => Ok(RuntimeEventKind::AssistantTurnFailed),
        _ => Err(anyhow!("unknown event_kind: {value}")),
    }
}
