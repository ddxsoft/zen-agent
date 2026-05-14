use anyhow::Result;
use zen_agent_domain::{AutonomyAuditEvent, AutonomyDecision, AutonomyLevel, DelegationScope};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyLevelSnapshot {
    pub workspace_id: String,
    pub level: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationScopeSnapshot {
    pub delegation_scope_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub autonomy_level: String,
    pub allowed_actions: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub allowed_channels: Vec<String>,
    pub state: String,
    pub grant_reason: String,
    pub revoke_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyDecisionSnapshot {
    pub decision_kind: String,
    pub action_kind: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyAuditEventSnapshot {
    pub autonomy_audit_event_id: String,
    pub workspace_id: String,
    pub event_kind: String,
    pub delegation_scope_id: String,
    pub decision_kind: String,
    pub action_kind: String,
    pub reason: String,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantDelegationScopeRequest {
    pub workspace_id: String,
    pub goal_id: String,
    pub autonomy_level: String,
    pub allowed_actions: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub allowed_channels: Vec<String>,
    pub starts_at: time::OffsetDateTime,
    pub expires_at: time::OffsetDateTime,
    pub grant_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyDecisionRequest {
    pub workspace_id: String,
    pub goal_id: Option<String>,
    pub session_id: Option<String>,
    pub action_kind: String,
    pub channel_adapter_id: Option<String>,
    pub tool_name: Option<String>,
    pub reason: String,
}

pub fn build_level_snapshot(
    workspace_id: impl Into<String>,
    level: AutonomyLevel,
) -> AutonomyLevelSnapshot {
    AutonomyLevelSnapshot {
        workspace_id: workspace_id.into(),
        level: level.as_str().to_owned(),
    }
}

pub fn build_delegation_scope_snapshot(scope: DelegationScope) -> Result<DelegationScopeSnapshot> {
    scope.validate()?;
    Ok(DelegationScopeSnapshot {
        delegation_scope_id: scope.delegation_scope_id.0.to_string(),
        workspace_id: scope.workspace_id,
        goal_id: scope.goal_id.0.to_string(),
        autonomy_level: scope.autonomy_level.as_str().to_owned(),
        allowed_actions: scope
            .allowed_actions
            .into_iter()
            .map(|action| action.as_str().to_owned())
            .collect(),
        allowed_tools: scope.allowed_tools,
        allowed_channels: scope.allowed_channels,
        state: scope.state.as_str().to_owned(),
        grant_reason: scope.grant_reason,
        revoke_reason: scope.revoke_reason,
    })
}

pub fn build_decision_snapshot(decision: AutonomyDecision) -> Result<AutonomyDecisionSnapshot> {
    decision.validate()?;
    Ok(AutonomyDecisionSnapshot {
        decision_kind: decision.kind.as_str().to_owned(),
        action_kind: decision.action_kind.as_str().to_owned(),
        reason: decision.reason,
    })
}

pub fn build_audit_event_snapshot(event: AutonomyAuditEvent) -> Result<AutonomyAuditEventSnapshot> {
    event.validate()?;
    let decision_kind = event
        .decision
        .as_ref()
        .map(|decision| decision.kind.as_str().to_owned())
        .unwrap_or_default();
    let action_kind = event
        .decision
        .as_ref()
        .map(|decision| decision.action_kind.as_str().to_owned())
        .unwrap_or_default();
    let reason = event
        .decision
        .as_ref()
        .map(|decision| decision.reason.clone())
        .unwrap_or_default();
    Ok(AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: event.autonomy_audit_event_id.0.to_string(),
        workspace_id: event.workspace_id,
        event_kind: event.event_kind.as_str().to_owned(),
        delegation_scope_id: event
            .delegation_scope_id
            .map(|delegation_scope_id| delegation_scope_id.0.to_string())
            .unwrap_or_default(),
        decision_kind,
        action_kind,
        reason,
        evidence: event.evidence,
    })
}
