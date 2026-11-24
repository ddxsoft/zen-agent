use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceRecordId, ProfileFact, ProfileFactId, ProfileFactKind, ProfileFactScope,
    ProfileFactState, UserId,
};
use zen_agent_ports::ProfileFactStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ProfileFactStorePort for SqliteRuntimeStateStore {
    async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact> {
        fact.validate()?;

        sqlx::query(
            r#"
            INSERT INTO profile_facts (
                profile_fact_id,
                owner_id,
                profile_key,
                workspace_id,
                kind,
                scope,
                state,
                value,
                explanation,
                confidence,
                stable_evidence_count,
                source_experience_ids_json,
                disabled_reason,
                reset_at,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
            ON CONFLICT(owner_id, profile_key) DO UPDATE SET
                workspace_id = excluded.workspace_id,
                kind = excluded.kind,
                scope = excluded.scope,
                state = excluded.state,
                value = excluded.value,
                explanation = excluded.explanation,
                confidence = excluded.confidence,
                stable_evidence_count = excluded.stable_evidence_count,
                source_experience_ids_json = excluded.source_experience_ids_json,
                disabled_reason = excluded.disabled_reason,
                reset_at = excluded.reset_at,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(fact.profile_fact_id.0.to_string())
        .bind(fact.owner_id.0.to_string())
        .bind(fact.profile_key.clone())
        .bind(fact.workspace_id.clone())
        .bind(fact.kind.as_str())
        .bind(fact.scope.as_str())
        .bind(fact.state.as_str())
        .bind(fact.value.clone())
        .bind(fact.explanation.clone())
        .bind(i64::from(fact.confidence))
        .bind(i64::from(fact.stable_evidence_count))
        .bind(serde_json::to_string(&fact.source_experience_ids)?)
        .bind(fact.disabled_reason.clone())
        .bind(fact.reset_at.map(format_timestamp).transpose()?)
        .bind(format_timestamp(fact.created_at)?)
        .bind(format_timestamp(fact.updated_at)?)
        .execute(&self.pool)
        .await?;

        self.get_profile_fact_by_key(&fact.owner_id, &fact.profile_key)
            .await?
            .ok_or_else(|| anyhow!("profile fact missing after upsert"))
    }

    async fn get_profile_fact(
        &self,
        owner_id: &UserId,
        profile_fact_id: &ProfileFactId,
    ) -> Result<Option<ProfileFact>> {
        let row = sqlx::query(
            r#"
            SELECT profile_fact_id, owner_id, profile_key, workspace_id, kind, scope, state, value,
                   explanation, confidence, stable_evidence_count, source_experience_ids_json,
                   disabled_reason, reset_at, created_at, updated_at
            FROM profile_facts
            WHERE owner_id = ?1 AND profile_fact_id = ?2
            "#,
        )
        .bind(owner_id.0.to_string())
        .bind(profile_fact_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_profile_fact_row).transpose()
    }

    async fn get_profile_fact_by_key(
        &self,
        owner_id: &UserId,
        profile_key: &str,
    ) -> Result<Option<ProfileFact>> {
        let row = sqlx::query(
            r#"
            SELECT profile_fact_id, owner_id, profile_key, workspace_id, kind, scope, state, value,
                   explanation, confidence, stable_evidence_count, source_experience_ids_json,
                   disabled_reason, reset_at, created_at, updated_at
            FROM profile_facts
            WHERE owner_id = ?1 AND profile_key = ?2
            "#,
        )
        .bind(owner_id.0.to_string())
        .bind(profile_key)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_profile_fact_row).transpose()
    }

    async fn list_profile_facts(
        &self,
        owner_id: &UserId,
        state: Option<ProfileFactState>,
        limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        let rows = if let Some(state) = state {
            sqlx::query(
                r#"
                SELECT profile_fact_id, owner_id, profile_key, workspace_id, kind, scope, state, value,
                       explanation, confidence, stable_evidence_count, source_experience_ids_json,
                       disabled_reason, reset_at, created_at, updated_at
                FROM profile_facts
                WHERE owner_id = ?1 AND state = ?2
                ORDER BY updated_at DESC, profile_fact_id DESC
                LIMIT ?3
                "#,
            )
            .bind(owner_id.0.to_string())
            .bind(state.as_str())
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT profile_fact_id, owner_id, profile_key, workspace_id, kind, scope, state, value,
                       explanation, confidence, stable_evidence_count, source_experience_ids_json,
                       disabled_reason, reset_at, created_at, updated_at
                FROM profile_facts
                WHERE owner_id = ?1
                ORDER BY updated_at DESC, profile_fact_id DESC
                LIMIT ?2
                "#,
            )
            .bind(owner_id.0.to_string())
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        };

        rows.into_iter().map(map_profile_fact_row).collect()
    }

    async fn list_active_profile_facts_for_context(
        &self,
        owner_id: &UserId,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        let rows = sqlx::query(
            r#"
            SELECT profile_fact_id, owner_id, profile_key, workspace_id, kind, scope, state, value,
                   explanation, confidence, stable_evidence_count, source_experience_ids_json,
                   disabled_reason, reset_at, created_at, updated_at
            FROM profile_facts
            WHERE
                owner_id = ?1
                AND state = 'ACTIVE'
                AND (
                    scope = 'USER'
                    OR (scope = 'WORKSPACE' AND workspace_id = ?2)
                )
            ORDER BY
                CASE scope
                    WHEN 'USER' THEN 0
                    WHEN 'WORKSPACE' THEN 1
                    ELSE 9
                END ASC,
                updated_at DESC,
                profile_fact_id DESC
            LIMIT ?3
            "#,
        )
        .bind(owner_id.0.to_string())
        .bind(workspace_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_profile_fact_row).collect()
    }

    async fn disable_profile_fact(
        &self,
        owner_id: &UserId,
        profile_fact_id: &ProfileFactId,
        reason: String,
    ) -> Result<Option<ProfileFact>> {
        let now = OffsetDateTime::now_utc();
        sqlx::query(
            r#"
            UPDATE profile_facts
            SET state = 'DISABLED',
                disabled_reason = ?3,
                updated_at = ?4
            WHERE owner_id = ?1 AND profile_fact_id = ?2
            "#,
        )
        .bind(owner_id.0.to_string())
        .bind(profile_fact_id.0.to_string())
        .bind(reason)
        .bind(format_timestamp(now)?)
        .execute(&self.pool)
        .await?;

        self.get_profile_fact(owner_id, profile_fact_id).await
    }

    async fn reset_profile_facts(&self, owner_id: &UserId) -> Result<u64> {
        let now = OffsetDateTime::now_utc();
        let result = sqlx::query(
            r#"
            UPDATE profile_facts
            SET state = 'RESET',
                reset_at = ?2,
                updated_at = ?2
            WHERE owner_id = ?1 AND state <> 'RESET'
            "#,
        )
        .bind(owner_id.0.to_string())
        .bind(format_timestamp(now)?)
        .execute(&self.pool)
        .await?;

        Ok(result.rows_affected())
    }
}

fn map_profile_fact_row(row: sqlx::sqlite::SqliteRow) -> Result<ProfileFact> {
    Ok(ProfileFact {
        profile_fact_id: ProfileFactId(Uuid::parse_str(row.get::<&str, _>("profile_fact_id"))?),
        owner_id: UserId(Uuid::parse_str(row.get::<&str, _>("owner_id"))?),
        profile_key: row.get("profile_key"),
        workspace_id: row.get("workspace_id"),
        kind: parse_profile_fact_kind(row.get::<&str, _>("kind"))?,
        scope: parse_profile_fact_scope(row.get::<&str, _>("scope"))?,
        state: parse_profile_fact_state(row.get::<&str, _>("state"))?,
        value: row.get("value"),
        explanation: row.get("explanation"),
        confidence: row.get::<i64, _>("confidence") as u8,
        stable_evidence_count: row.get::<i64, _>("stable_evidence_count") as u32,
        source_experience_ids: serde_json::from_str::<Vec<ExperienceRecordId>>(
            row.get::<&str, _>("source_experience_ids_json"),
        )?,
        disabled_reason: row.get("disabled_reason"),
        reset_at: row
            .get::<Option<String>, _>("reset_at")
            .map(|value| parse_timestamp(&value))
            .transpose()?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn parse_profile_fact_kind(value: &str) -> Result<ProfileFactKind> {
    match value {
        "PREFERENCE" => Ok(ProfileFactKind::Preference),
        "RISK" => Ok(ProfileFactKind::Risk),
        "WORKSPACE" => Ok(ProfileFactKind::Workspace),
        _ => Err(anyhow!("unknown profile fact kind: {value}")),
    }
}

fn parse_profile_fact_scope(value: &str) -> Result<ProfileFactScope> {
    match value {
        "USER" => Ok(ProfileFactScope::User),
        "WORKSPACE" => Ok(ProfileFactScope::Workspace),
        _ => Err(anyhow!("unknown profile fact scope: {value}")),
    }
}

fn parse_profile_fact_state(value: &str) -> Result<ProfileFactState> {
    match value {
        "CANDIDATE" => Ok(ProfileFactState::Candidate),
        "ACTIVE" => Ok(ProfileFactState::Active),
        "DISABLED" => Ok(ProfileFactState::Disabled),
        "RESET" => Ok(ProfileFactState::Reset),
        _ => Err(anyhow!("unknown profile fact state: {value}")),
    }
}
