use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningIntent, LearningIntentId, LearningIntentKind, LearningIntentReviewState,
    LearningIntentRiskLabel, LearningIntentRouteResult, LearningIntentRouteTarget,
    LearningIntentSourceLink, LearningSignal, SessionId, TaskId,
};
use zen_agent_ports::{ExperienceRecordStorePort, LearningIntentStorePort};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ExperienceRecordStorePort for SqliteRuntimeStateStore {
    async fn create_experience_record(&self, record: ExperienceRecord) -> Result<ExperienceRecord> {
        record.validate()?;

        sqlx::query(
            r#"
            INSERT INTO experience_records (
                experience_id,
                session_id,
                task_id,
                outcome,
                extraction_status,
                source_first_sequence_no,
                source_last_sequence_no,
                summary,
                signals_json,
                confidence,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
        )
        .bind(record.experience_id.0.to_string())
        .bind(record.session_id.0.to_string())
        .bind(record.task_id.0.to_string())
        .bind(record.outcome.as_str())
        .bind(record.extraction_status.as_str())
        .bind(record.source_first_sequence_no)
        .bind(record.source_last_sequence_no)
        .bind(record.summary.clone())
        .bind(serde_json::to_string(&record.signals)?)
        .bind(i64::from(record.confidence))
        .bind(format_timestamp(record.created_at)?)
        .bind(format_timestamp(record.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(record)
    }

    async fn get_experience_record(
        &self,
        experience_id: &ExperienceRecordId,
    ) -> Result<Option<ExperienceRecord>> {
        let row = sqlx::query(
            r#"
            SELECT experience_id, session_id, task_id, outcome, extraction_status,
                   source_first_sequence_no, source_last_sequence_no, summary,
                   signals_json, confidence, created_at, updated_at
            FROM experience_records
            WHERE experience_id = ?1
            "#,
        )
        .bind(experience_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_experience_row).transpose()
    }

    async fn get_experience_record_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ExperienceRecord>> {
        let row = sqlx::query(
            r#"
            SELECT experience_id, session_id, task_id, outcome, extraction_status,
                   source_first_sequence_no, source_last_sequence_no, summary,
                   signals_json, confidence, created_at, updated_at
            FROM experience_records
            WHERE task_id = ?1
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_experience_row).transpose()
    }

    async fn list_experience_records_for_session(
        &self,
        session_id: &SessionId,
        limit: usize,
    ) -> Result<Vec<ExperienceRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT experience_id, session_id, task_id, outcome, extraction_status,
                   source_first_sequence_no, source_last_sequence_no, summary,
                   signals_json, confidence, created_at, updated_at
            FROM experience_records
            WHERE session_id = ?1
            ORDER BY updated_at DESC, experience_id DESC
            LIMIT ?2
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_experience_row).collect()
    }
}

#[async_trait]
impl LearningIntentStorePort for SqliteRuntimeStateStore {
    async fn upsert_learning_intent(&self, mut intent: LearningIntent) -> Result<LearningIntent> {
        intent.validate()?;

        sqlx::query(
            r#"
            INSERT OR IGNORE INTO learning_intents (
                learning_intent_id,
                workspace_id,
                kind,
                proposed_content,
                confidence,
                risk_label,
                dedupe_key,
                review_state,
                source_session_id,
                source_task_id,
                source_goal_id,
                source_links_json,
                route_result_json,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            "#,
        )
        .bind(intent.learning_intent_id.0.to_string())
        .bind(intent.workspace_id.clone())
        .bind(intent.kind.as_str())
        .bind(intent.proposed_content.clone())
        .bind(i64::from(intent.confidence))
        .bind(intent.risk_label.as_str())
        .bind(intent.dedupe_key.clone())
        .bind(intent.review_state.as_str())
        .bind(intent.source_session_id.as_ref().map(|id| id.0.to_string()))
        .bind(intent.source_task_id.as_ref().map(|id| id.0.to_string()))
        .bind(intent.source_goal_id.clone())
        .bind(serde_json::to_string(&intent.source_links)?)
        .bind(
            intent
                .route_result
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        )
        .bind(format_timestamp(intent.created_at)?)
        .bind(format_timestamp(intent.updated_at)?)
        .execute(&self.pool)
        .await?;

        self.get_learning_intent_by_dedupe_key(&intent.workspace_id, &intent.dedupe_key)
            .await?
            .ok_or_else(|| anyhow!("learning intent upsert did not return a row"))
    }

    async fn get_learning_intent(&self, id: &LearningIntentId) -> Result<Option<LearningIntent>> {
        let sql = learning_intent_select_sql("WHERE learning_intent_id = ?1");
        let row = sqlx::query(&sql)
            .bind(id.0.to_string())
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_learning_intent_row).transpose()
    }

    async fn get_learning_intent_by_dedupe_key(
        &self,
        workspace_id: &str,
        dedupe_key: &str,
    ) -> Result<Option<LearningIntent>> {
        let sql = learning_intent_select_sql("WHERE workspace_id = ?1 AND dedupe_key = ?2");
        let row = sqlx::query(&sql)
            .bind(workspace_id)
            .bind(dedupe_key)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_learning_intent_row).transpose()
    }

    async fn list_learning_intents(
        &self,
        workspace_id: &str,
        state: Option<LearningIntentReviewState>,
        limit: usize,
    ) -> Result<Vec<LearningIntent>> {
        let rows = if let Some(state) = state {
            sqlx::query(
                r#"
                SELECT learning_intent_id, workspace_id, kind, proposed_content, confidence,
                       risk_label, dedupe_key, review_state, source_session_id, source_task_id,
                       source_goal_id, source_links_json, route_result_json, created_at, updated_at
                FROM learning_intents
                WHERE workspace_id = ?1 AND review_state = ?2
                ORDER BY updated_at DESC, learning_intent_id DESC
                LIMIT ?3
                "#,
            )
            .bind(workspace_id)
            .bind(state.as_str())
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT learning_intent_id, workspace_id, kind, proposed_content, confidence,
                       risk_label, dedupe_key, review_state, source_session_id, source_task_id,
                       source_goal_id, source_links_json, route_result_json, created_at, updated_at
                FROM learning_intents
                WHERE workspace_id = ?1
                ORDER BY updated_at DESC, learning_intent_id DESC
                LIMIT ?2
                "#,
            )
            .bind(workspace_id)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        };

        rows.into_iter().map(map_learning_intent_row).collect()
    }

    async fn update_learning_intent_review_state(
        &self,
        id: &LearningIntentId,
        state: LearningIntentReviewState,
        reviewed_by: &str,
        review_note: &str,
    ) -> Result<Option<LearningIntent>> {
        let updated_at = format_timestamp(time::OffsetDateTime::now_utc())?;
        sqlx::query(
            r#"
            UPDATE learning_intents
            SET review_state = ?2,
                reviewed_by = ?3,
                review_note = ?4,
                updated_at = ?5
            WHERE learning_intent_id = ?1
            "#,
        )
        .bind(id.0.to_string())
        .bind(state.as_str())
        .bind(reviewed_by)
        .bind(review_note)
        .bind(updated_at)
        .execute(&self.pool)
        .await?;

        self.get_learning_intent(id).await
    }

    async fn update_learning_intent_route_result(
        &self,
        id: &LearningIntentId,
        route_result: LearningIntentRouteResult,
    ) -> Result<Option<LearningIntent>> {
        let state = if route_result.degraded_reason.is_some() {
            LearningIntentReviewState::Degraded
        } else {
            LearningIntentReviewState::Routed
        };
        let updated_at = format_timestamp(time::OffsetDateTime::now_utc())?;
        sqlx::query(
            r#"
            UPDATE learning_intents
            SET review_state = ?2,
                route_result_json = ?3,
                updated_at = ?4
            WHERE learning_intent_id = ?1
            "#,
        )
        .bind(id.0.to_string())
        .bind(state.as_str())
        .bind(serde_json::to_string(&route_result)?)
        .bind(updated_at)
        .execute(&self.pool)
        .await?;

        self.get_learning_intent(id).await
    }
}

fn map_experience_row(row: sqlx::sqlite::SqliteRow) -> Result<ExperienceRecord> {
    Ok(ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::parse_str(row.get::<&str, _>("experience_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        outcome: parse_outcome(row.get::<&str, _>("outcome"))?,
        extraction_status: parse_extraction_status(row.get::<&str, _>("extraction_status"))?,
        source_first_sequence_no: row.get("source_first_sequence_no"),
        source_last_sequence_no: row.get("source_last_sequence_no"),
        summary: row.get("summary"),
        signals: serde_json::from_str::<Vec<LearningSignal>>(row.get::<&str, _>("signals_json"))?,
        confidence: row.get::<i64, _>("confidence") as u8,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn learning_intent_select_sql(where_clause: &'static str) -> String {
    format!(
        r#"
        SELECT learning_intent_id, workspace_id, kind, proposed_content, confidence,
               risk_label, dedupe_key, review_state, source_session_id, source_task_id,
               source_goal_id, source_links_json, route_result_json, created_at, updated_at
        FROM learning_intents
        {where_clause}
        "#
    )
}

fn map_learning_intent_row(row: sqlx::sqlite::SqliteRow) -> Result<LearningIntent> {
    let route_result_json: Option<String> = row.get("route_result_json");
    let source_session_id: Option<String> = row.get("source_session_id");
    let source_task_id: Option<String> = row.get("source_task_id");
    let mut intent = LearningIntent {
        learning_intent_id: LearningIntentId(Uuid::parse_str(
            row.get::<&str, _>("learning_intent_id"),
        )?),
        workspace_id: row.get("workspace_id"),
        kind: parse_learning_intent_kind(row.get::<&str, _>("kind"))?,
        proposed_content: row.get("proposed_content"),
        confidence: row.get::<i64, _>("confidence") as u8,
        risk_label: parse_learning_intent_risk(row.get::<&str, _>("risk_label"))?,
        dedupe_key: row.get("dedupe_key"),
        review_state: parse_learning_intent_state(row.get::<&str, _>("review_state"))?,
        source_session_id: source_session_id
            .map(|value| Uuid::parse_str(&value).map(SessionId))
            .transpose()?,
        source_task_id: source_task_id
            .map(|value| Uuid::parse_str(&value).map(TaskId))
            .transpose()?,
        source_goal_id: row.get("source_goal_id"),
        source_links: serde_json::from_str::<Vec<LearningIntentSourceLink>>(
            row.get::<&str, _>("source_links_json"),
        )?,
        route_result: route_result_json
            .map(|value| serde_json::from_str::<LearningIntentRouteResult>(&value))
            .transpose()?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    };
    intent.validate()?;
    Ok(intent)
}

fn parse_outcome(value: &str) -> Result<ExperienceOutcome> {
    match value {
        "SUCCEEDED" => Ok(ExperienceOutcome::Succeeded),
        "FAILED" => Ok(ExperienceOutcome::Failed),
        "BLOCKED" => Ok(ExperienceOutcome::Blocked),
        "ABANDONED" => Ok(ExperienceOutcome::Abandoned),
        _ => Err(anyhow!("unknown experience outcome: {value}")),
    }
}

fn parse_extraction_status(value: &str) -> Result<ExperienceExtractionStatus> {
    match value {
        "EXTRACTED" => Ok(ExperienceExtractionStatus::Extracted),
        "DEGRADED" => Ok(ExperienceExtractionStatus::Degraded),
        "SKIPPED" => Ok(ExperienceExtractionStatus::Skipped),
        _ => Err(anyhow!("unknown experience extraction status: {value}")),
    }
}

fn parse_learning_intent_kind(value: &str) -> Result<LearningIntentKind> {
    match value {
        "MEMORY_NOTE" => Ok(LearningIntentKind::MemoryNote),
        "PROFILE_FACT_UPDATE" => Ok(LearningIntentKind::ProfileFactUpdate),
        "SKILL_CANDIDATE" => Ok(LearningIntentKind::SkillCandidate),
        "GOAL_LEARNING_SUMMARY" => Ok(LearningIntentKind::GoalLearningSummary),
        "SCHEDULE_LEARNING_FEEDBACK" => Ok(LearningIntentKind::ScheduleLearningFeedback),
        "MEMORY_EVIDENCE_CHUNK" => Ok(LearningIntentKind::MemoryEvidenceChunk),
        _ => Err(anyhow!("unknown learning intent kind: {value}")),
    }
}

fn parse_learning_intent_state(value: &str) -> Result<LearningIntentReviewState> {
    match value {
        "PENDING_REVIEW" => Ok(LearningIntentReviewState::PendingReview),
        "APPROVED" => Ok(LearningIntentReviewState::Approved),
        "REJECTED" => Ok(LearningIntentReviewState::Rejected),
        "ROUTED" => Ok(LearningIntentReviewState::Routed),
        "DUPLICATE" => Ok(LearningIntentReviewState::Duplicate),
        "DEGRADED" => Ok(LearningIntentReviewState::Degraded),
        _ => Err(anyhow!("unknown learning intent review state: {value}")),
    }
}

fn parse_learning_intent_risk(value: &str) -> Result<LearningIntentRiskLabel> {
    match value {
        "LOW" => Ok(LearningIntentRiskLabel::Low),
        "MEDIUM" => Ok(LearningIntentRiskLabel::Medium),
        "HIGH" => Ok(LearningIntentRiskLabel::High),
        _ => Err(anyhow!("unknown learning intent risk label: {value}")),
    }
}

#[allow(dead_code)]
fn parse_learning_intent_route_target(value: &str) -> Result<LearningIntentRouteTarget> {
    match value {
        "PROFILE_FACT" => Ok(LearningIntentRouteTarget::ProfileFact),
        "SKILL_CANDIDATE" => Ok(LearningIntentRouteTarget::SkillCandidate),
        "MEMORY_EVIDENCE" => Ok(LearningIntentRouteTarget::MemoryEvidence),
        "GOAL_MEMORY_LINK" => Ok(LearningIntentRouteTarget::GoalMemoryLink),
        "DEFERRED_REVIEW" => Ok(LearningIntentRouteTarget::DeferredReview),
        _ => Err(anyhow!("unknown learning intent route target: {value}")),
    }
}
