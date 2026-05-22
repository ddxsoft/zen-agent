use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    CredentialReference, HookActionKind, HookAuditEvent, HookAuditEventId, HookDefinition, HookId,
    HookLifecycleEvent, HookName, HookSourceKind, HookState, HookTrustState,
};
use zen_agent_ports::{
    HookAuditEventQuery, HookAuditPort, HookDryRunProjectionSnapshot, HookEligibilityRequest,
    HookEligibilitySnapshot, HookLifecycleReadinessQuery, HookLifecycleReadinessSnapshot,
    HookRegistryPort, SetHookStateRequest,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl HookRegistryPort for SqliteRuntimeStateStore {
    async fn list_hook_definitions(&self) -> Result<Vec<HookDefinition>> {
        let rows = sqlx::query(
            r#"
            SELECT hook_id, hook_name, source_kind, source_id, lifecycle_events_json,
                   action_kind, state, trust_state, trust_policy_ref, credential_refs_json,
                   blocked_reason, created_at, updated_at
            FROM hook_definitions
            ORDER BY hook_name ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_hook_definition_row).collect()
    }

    async fn get_hook_definition(&self, name: &HookName) -> Result<Option<HookDefinition>> {
        let row = sqlx::query(
            r#"
            SELECT hook_id, hook_name, source_kind, source_id, lifecycle_events_json,
                   action_kind, state, trust_state, trust_policy_ref, credential_refs_json,
                   blocked_reason, created_at, updated_at
            FROM hook_definitions
            WHERE hook_name = ?1
            "#,
        )
        .bind(name.as_str())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_hook_definition_row).transpose()
    }

    async fn upsert_hook_definition(
        &self,
        mut definition: HookDefinition,
    ) -> Result<HookDefinition> {
        if !definition.action_kind.is_allowed_in_v0_6_4() && definition.blocked_reason.is_none() {
            definition.blocked_reason = Some("hook.action.execution_deferred".to_owned());
        }
        let existing = sqlx::query(
            r#"
            SELECT created_at
            FROM hook_definitions
            WHERE hook_name = ?1
            "#,
        )
        .bind(definition.hook_name.as_str())
        .fetch_optional(&self.pool)
        .await?;
        let created_at = existing
            .as_ref()
            .map(|row| row.get::<&str, _>("created_at").to_owned())
            .unwrap_or(format_timestamp(definition.created_at)?);
        let updated_at = OffsetDateTime::now_utc();

        let lifecycle_events_json = serde_json::to_string(
            &definition
                .lifecycle_events
                .iter()
                .map(|event| event.as_str())
                .collect::<Vec<_>>(),
        )?;
        let credential_refs_json = serde_json::to_string(
            &definition
                .credential_refs
                .iter()
                .map(|reference| reference.as_str())
                .collect::<Vec<_>>(),
        )?;

        sqlx::query(
            r#"
            INSERT INTO hook_definitions (
                hook_id,
                hook_name,
                source_kind,
                source_id,
                lifecycle_events_json,
                action_kind,
                state,
                trust_state,
                trust_policy_ref,
                credential_refs_json,
                blocked_reason,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(hook_name) DO UPDATE SET
                hook_id = excluded.hook_id,
                source_kind = excluded.source_kind,
                source_id = excluded.source_id,
                lifecycle_events_json = excluded.lifecycle_events_json,
                action_kind = excluded.action_kind,
                state = excluded.state,
                trust_state = excluded.trust_state,
                trust_policy_ref = excluded.trust_policy_ref,
                credential_refs_json = excluded.credential_refs_json,
                blocked_reason = excluded.blocked_reason,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(definition.hook_id.0.to_string())
        .bind(definition.hook_name.as_str())
        .bind(definition.source_kind.as_str())
        .bind(definition.source_id)
        .bind(lifecycle_events_json)
        .bind(definition.action_kind.as_str())
        .bind(definition.state.as_str())
        .bind(definition.trust_state.as_str())
        .bind(definition.trust_policy_ref)
        .bind(credential_refs_json)
        .bind(definition.blocked_reason)
        .bind(created_at)
        .bind(format_timestamp(updated_at)?)
        .execute(&self.pool)
        .await?;

        self.get_hook_definition(&definition.hook_name)
            .await?
            .ok_or_else(|| anyhow!("hook definition missing after upsert"))
    }

    async fn set_hook_state(&self, request: SetHookStateRequest) -> Result<Option<HookDefinition>> {
        let Some(existing) = self.get_hook_definition(&request.hook_name).await? else {
            return Ok(None);
        };
        let blocked_reason =
            blocked_reason_for_state(&existing, request.state, request.reason_code);
        sqlx::query(
            r#"
            UPDATE hook_definitions
            SET state = ?2, blocked_reason = ?3, updated_at = ?4
            WHERE hook_name = ?1
            "#,
        )
        .bind(request.hook_name.as_str())
        .bind(request.state.as_str())
        .bind(blocked_reason)
        .bind(format_timestamp(OffsetDateTime::now_utc())?)
        .execute(&self.pool)
        .await?;

        self.get_hook_definition(&request.hook_name).await
    }

    async fn lifecycle_readiness(
        &self,
        _query: HookLifecycleReadinessQuery,
    ) -> Result<HookLifecycleReadinessSnapshot> {
        let hooks = self.list_hook_definitions().await?;
        Ok(HookLifecycleReadinessSnapshot::from_definitions(hooks))
    }

    async fn evaluate_eligibility(
        &self,
        request: HookEligibilityRequest,
    ) -> Result<Vec<HookEligibilitySnapshot>> {
        Ok(self
            .list_hook_definitions()
            .await?
            .into_iter()
            .filter(|hook| hook.lifecycle_events.contains(&request.lifecycle_event))
            .map(|hook| {
                HookEligibilitySnapshot::from_definition_for_event(hook, request.lifecycle_event)
            })
            .collect())
    }

    async fn dry_run_lifecycle(
        &self,
        request: HookEligibilityRequest,
    ) -> Result<HookDryRunProjectionSnapshot> {
        let total_hooks = self.list_hook_definitions().await?.len();
        let eligibility = self.evaluate_eligibility(request).await?;
        Ok(HookDryRunProjectionSnapshot::from_eligibility(
            request.lifecycle_event,
            request.dry_run_mode,
            eligibility,
            total_hooks,
        ))
    }
}

#[async_trait]
impl HookAuditPort for SqliteRuntimeStateStore {
    async fn record_hook_audit_event(&self, event: HookAuditEvent) -> Result<()> {
        let credential_ref_summaries_json =
            serde_json::to_string(&event.credential_ref_summaries)?;
        let side_effects_json = serde_json::to_string(&event.side_effects)?;

        sqlx::query(
            r#"
            INSERT INTO hook_audit_events (
                audit_event_id,
                hook_id,
                hook_name,
                lifecycle_event,
                source_kind,
                source_id,
                action_kind,
                state,
                trust_state,
                trust_policy_ref,
                matched,
                blocked_reason,
                credential_ref_summaries_json,
                redaction_marker,
                side_effects_json,
                evidence_bytes,
                observed_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
            "#,
        )
        .bind(event.audit_event_id.0.to_string())
        .bind(event.hook_id.0.to_string())
        .bind(event.hook_name.as_str())
        .bind(event.lifecycle_event.as_str())
        .bind(event.source_kind.as_str())
        .bind(event.source_id)
        .bind(event.action_kind.as_str())
        .bind(event.state.as_str())
        .bind(event.trust_state.as_str())
        .bind(event.trust_policy_ref)
        .bind(i64::from(event.matched))
        .bind(event.blocked_reason)
        .bind(credential_ref_summaries_json)
        .bind(event.redaction_marker)
        .bind(side_effects_json)
        .bind(i64::from(event.evidence_bytes))
        .bind(format_timestamp(event.observed_at)?)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn list_hook_audit_events(
        &self,
        query: HookAuditEventQuery,
    ) -> Result<Vec<HookAuditEvent>> {
        let rows = match (query.hook_name.as_ref(), query.lifecycle_event) {
            (Some(hook_name), Some(lifecycle_event)) => {
                sqlx::query(
                    r#"
                    SELECT audit_event_id, hook_id, hook_name, lifecycle_event, source_kind,
                           source_id, action_kind, state, trust_state, trust_policy_ref,
                           matched, blocked_reason, credential_ref_summaries_json,
                           redaction_marker, side_effects_json, evidence_bytes, observed_at
                    FROM hook_audit_events
                    WHERE hook_name = ?1 AND lifecycle_event = ?2
                    ORDER BY observed_at DESC, audit_event_id DESC
                    LIMIT ?3
                    "#,
                )
                .bind(hook_name.as_str())
                .bind(lifecycle_event.as_str())
                .bind(query.limit as i64)
                .fetch_all(&self.pool)
                .await?
            }
            (Some(hook_name), None) => {
                sqlx::query(
                    r#"
                    SELECT audit_event_id, hook_id, hook_name, lifecycle_event, source_kind,
                           source_id, action_kind, state, trust_state, trust_policy_ref,
                           matched, blocked_reason, credential_ref_summaries_json,
                           redaction_marker, side_effects_json, evidence_bytes, observed_at
                    FROM hook_audit_events
                    WHERE hook_name = ?1
                    ORDER BY observed_at DESC, audit_event_id DESC
                    LIMIT ?2
                    "#,
                )
                .bind(hook_name.as_str())
                .bind(query.limit as i64)
                .fetch_all(&self.pool)
                .await?
            }
            (None, Some(lifecycle_event)) => {
                sqlx::query(
                    r#"
                    SELECT audit_event_id, hook_id, hook_name, lifecycle_event, source_kind,
                           source_id, action_kind, state, trust_state, trust_policy_ref,
                           matched, blocked_reason, credential_ref_summaries_json,
                           redaction_marker, side_effects_json, evidence_bytes, observed_at
                    FROM hook_audit_events
                    WHERE lifecycle_event = ?1
                    ORDER BY observed_at DESC, audit_event_id DESC
                    LIMIT ?2
                    "#,
                )
                .bind(lifecycle_event.as_str())
                .bind(query.limit as i64)
                .fetch_all(&self.pool)
                .await?
            }
            (None, None) => {
                sqlx::query(
                    r#"
                    SELECT audit_event_id, hook_id, hook_name, lifecycle_event, source_kind,
                           source_id, action_kind, state, trust_state, trust_policy_ref,
                           matched, blocked_reason, credential_ref_summaries_json,
                           redaction_marker, side_effects_json, evidence_bytes, observed_at
                    FROM hook_audit_events
                    ORDER BY observed_at DESC, audit_event_id DESC
                    LIMIT ?1
                    "#,
                )
                .bind(query.limit as i64)
                .fetch_all(&self.pool)
                .await?
            }
        };

        rows.into_iter().map(map_hook_audit_event_row).collect()
    }
}

fn blocked_reason_for_state(
    definition: &HookDefinition,
    state: HookState,
    reason_code: Option<String>,
) -> Option<String> {
    match state {
        HookState::Disabled => {
            Some(reason_code.unwrap_or_else(|| "hook.disabled_by_operator".to_owned()))
        }
        HookState::Enabled if !definition.action_kind.is_allowed_in_v0_6_4() => {
            Some("hook.action.execution_deferred".to_owned())
        }
        HookState::Enabled => None,
        HookState::Blocked | HookState::SetupNeeded => reason_code,
    }
}

fn map_hook_definition_row(row: sqlx::sqlite::SqliteRow) -> Result<HookDefinition> {
    let lifecycle_event_values =
        serde_json::from_str::<Vec<String>>(row.get::<&str, _>("lifecycle_events_json"))?;
    let lifecycle_events = lifecycle_event_values
        .iter()
        .map(|value| parse_hook_lifecycle_event(value))
        .collect::<Result<Vec<_>>>()?;
    let credential_ref_values =
        serde_json::from_str::<Vec<String>>(row.get::<&str, _>("credential_refs_json"))?;
    let credential_refs = credential_ref_values
        .into_iter()
        .map(CredentialReference::new)
        .collect::<Result<Vec<_>>>()?;

    Ok(HookDefinition {
        hook_id: HookId(Uuid::parse_str(row.get::<&str, _>("hook_id"))?),
        hook_name: HookName::new(row.get::<&str, _>("hook_name"))?,
        source_kind: parse_hook_source_kind(row.get::<&str, _>("source_kind"))?,
        source_id: row.get("source_id"),
        lifecycle_events,
        action_kind: parse_hook_action_kind(row.get::<&str, _>("action_kind"))?,
        state: parse_hook_state(row.get::<&str, _>("state"))?,
        trust_state: parse_hook_trust_state(row.get::<&str, _>("trust_state"))?,
        trust_policy_ref: row.get("trust_policy_ref"),
        credential_refs,
        blocked_reason: row.get("blocked_reason"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn parse_hook_source_kind(value: &str) -> Result<HookSourceKind> {
    match value {
        "service" => Ok(HookSourceKind::Service),
        "config" => Ok(HookSourceKind::Config),
        "plugin" => Ok(HookSourceKind::Plugin),
        "skill_package" => Ok(HookSourceKind::SkillPackage),
        "mcp" => Ok(HookSourceKind::Mcp),
        "external" => Ok(HookSourceKind::External),
        _ => Err(anyhow!("unknown hook source kind: {value}")),
    }
}

fn parse_hook_lifecycle_event(value: &str) -> Result<HookLifecycleEvent> {
    match value {
        "user_prompt_submitted" => Ok(HookLifecycleEvent::UserPromptSubmitted),
        "pre_tool_use" => Ok(HookLifecycleEvent::PreToolUse),
        "post_tool_use" => Ok(HookLifecycleEvent::PostToolUse),
        "assistant_turn_completed" => Ok(HookLifecycleEvent::AssistantTurnCompleted),
        "compaction_checkpoint" => Ok(HookLifecycleEvent::CompactionCheckpoint),
        _ => Err(anyhow!("unknown hook lifecycle event: {value}")),
    }
}

fn parse_hook_action_kind(value: &str) -> Result<HookActionKind> {
    match value {
        "audit_only" => Ok(HookActionKind::AuditOnly),
        "prompt_context" => Ok(HookActionKind::PromptContext),
        "external_command" => Ok(HookActionKind::ExternalCommand),
        "http_request" => Ok(HookActionKind::HttpRequest),
        "plugin_callback" => Ok(HookActionKind::PluginCallback),
        _ => Err(anyhow!("unknown hook action kind: {value}")),
    }
}

fn parse_hook_state(value: &str) -> Result<HookState> {
    match value {
        "enabled" => Ok(HookState::Enabled),
        "disabled" => Ok(HookState::Disabled),
        "blocked" => Ok(HookState::Blocked),
        "setup_needed" => Ok(HookState::SetupNeeded),
        _ => Err(anyhow!("unknown hook state: {value}")),
    }
}

fn parse_hook_trust_state(value: &str) -> Result<HookTrustState> {
    match value {
        "trusted" => Ok(HookTrustState::Trusted),
        "needs_review" => Ok(HookTrustState::NeedsReview),
        "blocked" => Ok(HookTrustState::Blocked),
        "unknown" => Ok(HookTrustState::Unknown),
        _ => Err(anyhow!("unknown hook trust state: {value}")),
    }
}

fn map_hook_audit_event_row(row: sqlx::sqlite::SqliteRow) -> Result<HookAuditEvent> {
    Ok(HookAuditEvent {
        audit_event_id: HookAuditEventId(Uuid::parse_str(row.get::<&str, _>("audit_event_id"))?),
        hook_id: HookId(Uuid::parse_str(row.get::<&str, _>("hook_id"))?),
        hook_name: HookName::new(row.get::<&str, _>("hook_name"))?,
        lifecycle_event: parse_hook_lifecycle_event(row.get::<&str, _>("lifecycle_event"))?,
        source_kind: parse_hook_source_kind(row.get::<&str, _>("source_kind"))?,
        source_id: row.get("source_id"),
        action_kind: parse_hook_action_kind(row.get::<&str, _>("action_kind"))?,
        state: parse_hook_state(row.get::<&str, _>("state"))?,
        trust_state: parse_hook_trust_state(row.get::<&str, _>("trust_state"))?,
        trust_policy_ref: row.get("trust_policy_ref"),
        matched: row.get::<i64, _>("matched") == 1,
        blocked_reason: row.get("blocked_reason"),
        credential_ref_summaries: serde_json::from_str::<Vec<String>>(row.get::<&str, _>(
            "credential_ref_summaries_json",
        ))?,
        redaction_marker: row.get("redaction_marker"),
        side_effects: serde_json::from_str::<Vec<String>>(
            row.get::<&str, _>("side_effects_json"),
        )?,
        evidence_bytes: row.get::<i64, _>("evidence_bytes") as u32,
        observed_at: parse_timestamp(row.get::<&str, _>("observed_at"))?,
    })
}
