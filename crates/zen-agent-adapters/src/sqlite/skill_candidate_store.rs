use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SkillCandidate, SkillCandidateContentBlock, SkillCandidateId, SkillCandidateReviewDecision,
    SkillCandidateRiskLabel, SkillCandidateSourceLink, SkillCandidateState,
};
use zen_agent_ports::SkillCandidateStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl SkillCandidateStorePort for SqliteRuntimeStateStore {
    async fn upsert_skill_candidate(&self, candidate: SkillCandidate) -> Result<SkillCandidate> {
        candidate.validate()?;

        sqlx::query(
            r#"
            INSERT INTO skill_candidates (
                skill_candidate_id,
                dedupe_key,
                title,
                rationale,
                proposed_blocks_json,
                source_links_json,
                risk_label,
                state,
                confidence,
                review_decision_json,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(dedupe_key) DO UPDATE SET
                title = excluded.title,
                rationale = excluded.rationale,
                proposed_blocks_json = excluded.proposed_blocks_json,
                source_links_json = excluded.source_links_json,
                risk_label = excluded.risk_label,
                state = excluded.state,
                confidence = excluded.confidence,
                review_decision_json = excluded.review_decision_json,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(candidate.skill_candidate_id.0.to_string())
        .bind(candidate.dedupe_key.clone())
        .bind(candidate.title.clone())
        .bind(candidate.rationale.clone())
        .bind(serde_json::to_string(&candidate.proposed_blocks)?)
        .bind(serde_json::to_string(&candidate.source_links)?)
        .bind(candidate.risk_label.as_str())
        .bind(candidate.state.as_str())
        .bind(i64::from(candidate.confidence))
        .bind(
            candidate
                .review_decision
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        )
        .bind(format_timestamp(candidate.created_at)?)
        .bind(format_timestamp(candidate.updated_at)?)
        .execute(&self.pool)
        .await?;

        self.get_skill_candidate_by_dedupe_key(&candidate.dedupe_key)
            .await?
            .ok_or_else(|| anyhow!("skill candidate missing after upsert"))
    }

    async fn get_skill_candidate(&self, id: &SkillCandidateId) -> Result<Option<SkillCandidate>> {
        let row = sqlx::query(
            r#"
            SELECT skill_candidate_id, dedupe_key, title, rationale, proposed_blocks_json,
                   source_links_json, risk_label, state, confidence, review_decision_json,
                   created_at, updated_at
            FROM skill_candidates
            WHERE skill_candidate_id = ?1
            "#,
        )
        .bind(id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_skill_candidate_row).transpose()
    }

    async fn get_skill_candidate_by_dedupe_key(
        &self,
        dedupe_key: &str,
    ) -> Result<Option<SkillCandidate>> {
        let row = sqlx::query(
            r#"
            SELECT skill_candidate_id, dedupe_key, title, rationale, proposed_blocks_json,
                   source_links_json, risk_label, state, confidence, review_decision_json,
                   created_at, updated_at
            FROM skill_candidates
            WHERE dedupe_key = ?1
            "#,
        )
        .bind(dedupe_key)
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_skill_candidate_row).transpose()
    }

    async fn list_skill_candidates(
        &self,
        state: Option<SkillCandidateState>,
        limit: usize,
    ) -> Result<Vec<SkillCandidate>> {
        let bounded_limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = if let Some(state) = state {
            sqlx::query(
                r#"
                SELECT skill_candidate_id, dedupe_key, title, rationale, proposed_blocks_json,
                       source_links_json, risk_label, state, confidence, review_decision_json,
                       created_at, updated_at
                FROM skill_candidates
                WHERE state = ?1
                ORDER BY updated_at DESC, skill_candidate_id DESC
                LIMIT ?2
                "#,
            )
            .bind(state.as_str())
            .bind(bounded_limit)
            .fetch_all(&self.read_pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT skill_candidate_id, dedupe_key, title, rationale, proposed_blocks_json,
                       source_links_json, risk_label, state, confidence, review_decision_json,
                       created_at, updated_at
                FROM skill_candidates
                ORDER BY updated_at DESC, skill_candidate_id DESC
                LIMIT ?1
                "#,
            )
            .bind(bounded_limit)
            .fetch_all(&self.read_pool)
            .await?
        };

        rows.into_iter().map(map_skill_candidate_row).collect()
    }

    async fn review_skill_candidate(
        &self,
        id: &SkillCandidateId,
        state: SkillCandidateState,
        operator_note: String,
    ) -> Result<Option<SkillCandidate>> {
        if !matches!(
            state,
            SkillCandidateState::Accepted
                | SkillCandidateState::Rejected
                | SkillCandidateState::Archived
        ) {
            return Err(anyhow!(
                "skill candidate review state must be ACCEPTED, REJECTED, or ARCHIVED"
            ));
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            r#"
            SELECT skill_candidate_id, dedupe_key, title, rationale, proposed_blocks_json,
                   source_links_json, risk_label, state, confidence, review_decision_json,
                   created_at, updated_at
            FROM skill_candidates
            WHERE skill_candidate_id = ?1
            "#,
        )
        .bind(id.0.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(mut candidate) = row.map(map_skill_candidate_row).transpose()? else {
            tx.rollback().await?;
            return Ok(None);
        };
        let now = OffsetDateTime::now_utc();
        candidate.state = state;
        candidate.review_decision = Some(SkillCandidateReviewDecision {
            decision: state.as_str().to_owned(),
            operator_note,
            decided_at: now,
        });
        candidate.updated_at = now;
        let review_json = candidate
            .review_decision
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        sqlx::query(
            r#"
            UPDATE skill_candidates
            SET state = ?2,
                review_decision_json = ?3,
                updated_at = ?4
            WHERE skill_candidate_id = ?1
            "#,
        )
        .bind(candidate.skill_candidate_id.0.to_string())
        .bind(candidate.state.as_str())
        .bind(review_json)
        .bind(format_timestamp(candidate.updated_at)?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(candidate))
    }
}

fn map_skill_candidate_row(row: sqlx::sqlite::SqliteRow) -> Result<SkillCandidate> {
    Ok(SkillCandidate {
        skill_candidate_id: SkillCandidateId(Uuid::parse_str(
            row.get::<&str, _>("skill_candidate_id"),
        )?),
        dedupe_key: row.get("dedupe_key"),
        title: row.get("title"),
        rationale: row.get("rationale"),
        proposed_blocks: serde_json::from_str::<Vec<SkillCandidateContentBlock>>(
            row.get::<&str, _>("proposed_blocks_json"),
        )?,
        source_links: serde_json::from_str::<Vec<SkillCandidateSourceLink>>(
            row.get::<&str, _>("source_links_json"),
        )?,
        risk_label: parse_skill_candidate_risk_label(row.get::<&str, _>("risk_label"))?,
        state: parse_skill_candidate_state(row.get::<&str, _>("state"))?,
        confidence: row.get::<i64, _>("confidence") as u8,
        review_decision: row
            .get::<Option<String>, _>("review_decision_json")
            .map(|value| serde_json::from_str::<SkillCandidateReviewDecision>(&value))
            .transpose()?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn parse_skill_candidate_risk_label(value: &str) -> Result<SkillCandidateRiskLabel> {
    match value {
        "LOW" => Ok(SkillCandidateRiskLabel::Low),
        "MEDIUM" => Ok(SkillCandidateRiskLabel::Medium),
        "HIGH" => Ok(SkillCandidateRiskLabel::High),
        _ => Err(anyhow!("unknown skill candidate risk label: {value}")),
    }
}

fn parse_skill_candidate_state(value: &str) -> Result<SkillCandidateState> {
    match value {
        "PROPOSED" => Ok(SkillCandidateState::Proposed),
        "NEEDS_REVIEW" => Ok(SkillCandidateState::NeedsReview),
        "ACCEPTED" => Ok(SkillCandidateState::Accepted),
        "REJECTED" => Ok(SkillCandidateState::Rejected),
        "ARCHIVED" => Ok(SkillCandidateState::Archived),
        _ => Err(anyhow!("unknown skill candidate state: {value}")),
    }
}
