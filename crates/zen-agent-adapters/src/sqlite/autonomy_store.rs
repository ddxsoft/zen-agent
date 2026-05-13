use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    AutonomyActionKind, AutonomyAuditEvent, AutonomyAuditEventId, AutonomyAuditEventKind,
    AutonomyDecision, AutonomyDecisionKind, AutonomyLevel, DelegationScope, DelegationScopeId,
    DelegationScopeState, StewardshipGoalId,
};
use zen_agent_ports::AutonomyStorePort;

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

#[async_trait]
impl AutonomyStorePort for SqliteRuntimeStateStore {
    async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: AutonomyLevel,
    ) -> Result<AutonomyLevel> {
        let now = format_timestamp(OffsetDateTime::now_utc())?;
        sqlx::query(
            r#"
            INSERT INTO workspace_autonomy_levels (workspace_id, level, updated_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(workspace_id) DO UPDATE SET
                level = excluded.level,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(workspace_id)
        .bind(level.as_str())
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(level)
    }

    async fn get_workspace_autonomy_level(&self, workspace_id: &str) -> Result<AutonomyLevel> {
        let row = sqlx::query(
            r#"
            SELECT level
            FROM workspace_autonomy_levels
            WHERE workspace_id = ?1
            "#,
        )
        .bind(workspace_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| AutonomyLevel::from_str(row.get::<&str, _>("level")))
            .transpose()
            .map(|level| level.unwrap_or(AutonomyLevel::ObserveOnly))
    }

    async fn upsert_delegation_scope(&self, scope: DelegationScope) -> Result<DelegationScope> {
        scope.validate()?;
        sqlx::query(
            r#"
            INSERT INTO delegation_scopes (
                delegation_scope_id, workspace_id, goal_id, autonomy_level,
                allowed_actions_json, allowed_tools_json, allowed_channels_json,
                state, starts_at, expires_at, grant_reason, revoke_reason,
                created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
            ON CONFLICT(delegation_scope_id) DO UPDATE SET
                workspace_id = excluded.workspace_id,
                goal_id = excluded.goal_id,
                autonomy_level = excluded.autonomy_level,
                allowed_actions_json = excluded.allowed_actions_json,
                allowed_tools_json = excluded.allowed_tools_json,
                allowed_channels_json = excluded.allowed_channels_json,
                state = excluded.state,
                starts_at = excluded.starts_at,
                expires_at = excluded.expires_at,
                grant_reason = excluded.grant_reason,
                revoke_reason = excluded.revoke_reason,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(scope.delegation_scope_id.0.to_string())
        .bind(scope.workspace_id.clone())
        .bind(scope.goal_id.0.to_string())
        .bind(scope.autonomy_level.as_str())
        .bind(actions_to_json(&scope.allowed_actions)?)
        .bind(serde_json::to_string(&scope.allowed_tools)?)
        .bind(serde_json::to_string(&scope.allowed_channels)?)
        .bind(scope.state.as_str())
        .bind(format_timestamp(scope.starts_at)?)
        .bind(format_timestamp(scope.expires_at)?)
        .bind(scope.grant_reason.clone())
        .bind(scope.revoke_reason.clone())
        .bind(format_timestamp(scope.created_at)?)
        .bind(format_timestamp(scope.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(scope)
    }

    async fn get_delegation_scope(
        &self,
        scope_id: &DelegationScopeId,
    ) -> Result<Option<DelegationScope>> {
        let row = sqlx::query(
            r#"
            SELECT delegation_scope_id, workspace_id, goal_id, autonomy_level,
                   allowed_actions_json, allowed_tools_json, allowed_channels_json,
                   state, starts_at, expires_at, grant_reason, revoke_reason,
                   created_at, updated_at
            FROM delegation_scopes
            WHERE delegation_scope_id = ?1
            "#,
        )
        .bind(scope_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_delegation_scope_row).transpose()
    }

    async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<DelegationScope>> {
        let rows = if let Some(state) = state {
            sqlx::query(
                r#"
                SELECT delegation_scope_id, workspace_id, goal_id, autonomy_level,
                       allowed_actions_json, allowed_tools_json, allowed_channels_json,
                       state, starts_at, expires_at, grant_reason, revoke_reason,
                       created_at, updated_at
                FROM delegation_scopes
                WHERE workspace_id = ?1 AND state = ?2
                ORDER BY updated_at DESC, delegation_scope_id DESC
                LIMIT ?3
                "#,
            )
            .bind(workspace_id)
            .bind(state)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT delegation_scope_id, workspace_id, goal_id, autonomy_level,
                       allowed_actions_json, allowed_tools_json, allowed_channels_json,
                       state, starts_at, expires_at, grant_reason, revoke_reason,
                       created_at, updated_at
                FROM delegation_scopes
                WHERE workspace_id = ?1
                ORDER BY updated_at DESC, delegation_scope_id DESC
                LIMIT ?2
                "#,
            )
            .bind(workspace_id)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        };
        rows.into_iter().map(map_delegation_scope_row).collect()
    }

    async fn list_active_delegations_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        now: OffsetDateTime,
    ) -> Result<Vec<DelegationScope>> {
        let now = format_timestamp(now)?;
        let rows = sqlx::query(
            r#"
            SELECT delegation_scope_id, workspace_id, goal_id, autonomy_level,
                   allowed_actions_json, allowed_tools_json, allowed_channels_json,
                   state, starts_at, expires_at, grant_reason, revoke_reason,
                   created_at, updated_at
            FROM delegation_scopes
            WHERE goal_id = ?1
              AND state = 'ACTIVE'
              AND starts_at <= ?2
              AND expires_at > ?2
            ORDER BY expires_at ASC, delegation_scope_id ASC
            "#,
        )
        .bind(goal_id.0.to_string())
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_delegation_scope_row).collect()
    }

    async fn record_autonomy_audit_event(
        &self,
        event: AutonomyAuditEvent,
    ) -> Result<AutonomyAuditEvent> {
        event.validate()?;
        let (decision_kind, action_kind, reason) = event
            .decision
            .as_ref()
            .map(|decision| {
                (
                    decision.kind.as_str().to_owned(),
                    decision.action_kind.as_str().to_owned(),
                    decision.reason.clone(),
                )
            })
            .unwrap_or_else(|| (String::new(), String::new(), String::new()));
        sqlx::query(
            r#"
            INSERT INTO autonomy_audit_events (
                autonomy_audit_event_id, workspace_id, event_kind, delegation_scope_id,
                decision_kind, action_kind, reason, evidence, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            "#,
        )
        .bind(event.autonomy_audit_event_id.0.to_string())
        .bind(event.workspace_id.clone())
        .bind(event.event_kind.as_str())
        .bind(
            event
                .delegation_scope_id
                .as_ref()
                .map(|scope_id| scope_id.0.to_string()),
        )
        .bind(decision_kind)
        .bind(action_kind)
        .bind(reason)
        .bind(event.evidence.clone())
        .bind(format_timestamp(event.created_at)?)
        .execute(&self.pool)
        .await?;
        Ok(event)
    }

    async fn get_autonomy_audit_event(
        &self,
        event_id: &AutonomyAuditEventId,
    ) -> Result<Option<AutonomyAuditEvent>> {
        let row = sqlx::query(
            r#"
            SELECT autonomy_audit_event_id, workspace_id, event_kind, delegation_scope_id,
                   decision_kind, action_kind, reason, evidence, created_at
            FROM autonomy_audit_events
            WHERE autonomy_audit_event_id = ?1
            "#,
        )
        .bind(event_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_audit_event_row).transpose()
    }

    async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<AutonomyAuditEvent>> {
        let rows = sqlx::query(
            r#"
            SELECT autonomy_audit_event_id, workspace_id, event_kind, delegation_scope_id,
                   decision_kind, action_kind, reason, evidence, created_at
            FROM autonomy_audit_events
            WHERE workspace_id = ?1
            ORDER BY created_at DESC, autonomy_audit_event_id DESC
            LIMIT ?2
            "#,
        )
        .bind(workspace_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_audit_event_row).collect()
    }
}

fn map_delegation_scope_row(row: sqlx::sqlite::SqliteRow) -> Result<DelegationScope> {
    Ok(DelegationScope {
        delegation_scope_id: DelegationScopeId(Uuid::parse_str(
            row.get::<&str, _>("delegation_scope_id"),
        )?),
        workspace_id: row.get("workspace_id"),
        goal_id: StewardshipGoalId(Uuid::parse_str(row.get::<&str, _>("goal_id"))?),
        autonomy_level: AutonomyLevel::from_str(row.get::<&str, _>("autonomy_level"))?,
        allowed_actions: parse_actions(row.get::<&str, _>("allowed_actions_json"))?,
        allowed_tools: serde_json::from_str(row.get::<&str, _>("allowed_tools_json"))?,
        allowed_channels: serde_json::from_str(row.get::<&str, _>("allowed_channels_json"))?,
        state: DelegationScopeState::from_str(row.get::<&str, _>("state"))?,
        starts_at: parse_timestamp(row.get::<&str, _>("starts_at"))?,
        expires_at: parse_timestamp(row.get::<&str, _>("expires_at"))?,
        grant_reason: row.get("grant_reason"),
        revoke_reason: row.get("revoke_reason"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_audit_event_row(row: sqlx::sqlite::SqliteRow) -> Result<AutonomyAuditEvent> {
    let decision_kind: String = row.get("decision_kind");
    let action_kind: String = row.get("action_kind");
    let reason: String = row.get("reason");
    let created_at = parse_timestamp(row.get::<&str, _>("created_at"))?;
    let decision = if decision_kind.trim().is_empty() || action_kind.trim().is_empty() {
        None
    } else {
        Some(AutonomyDecision {
            kind: AutonomyDecisionKind::from_str(&decision_kind)?,
            action_kind: AutonomyActionKind::from_str(&action_kind)?,
            reason,
            decided_at: created_at,
        })
    };
    Ok(AutonomyAuditEvent {
        autonomy_audit_event_id: AutonomyAuditEventId(Uuid::parse_str(
            row.get::<&str, _>("autonomy_audit_event_id"),
        )?),
        workspace_id: row.get("workspace_id"),
        event_kind: AutonomyAuditEventKind::from_str(row.get::<&str, _>("event_kind"))?,
        delegation_scope_id: row
            .get::<Option<String>, _>("delegation_scope_id")
            .map(|value| Uuid::parse_str(&value).map(DelegationScopeId))
            .transpose()?,
        decision,
        evidence: row.get("evidence"),
        created_at,
    })
}

fn actions_to_json(actions: &[AutonomyActionKind]) -> Result<String> {
    let values: Vec<&str> = actions.iter().map(AutonomyActionKind::as_str).collect();
    Ok(serde_json::to_string(&values)?)
}

fn parse_actions(value: &str) -> Result<Vec<AutonomyActionKind>> {
    let values: Vec<String> = serde_json::from_str(value)?;
    values
        .into_iter()
        .map(|value| AutonomyActionKind::from_str(&value))
        .collect()
}
