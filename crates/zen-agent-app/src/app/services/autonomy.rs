use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    AutonomyActionKind, AutonomyAuditEvent, AutonomyAuditEventKind, AutonomyDecision,
    AutonomyDecisionKind, AutonomyLevel, DelegationScope, DelegationScopeId, PolicyDecisionOutcome,
    StewardshipGoalId, ToolPolicyRequest,
};
use zen_agent_ports::{AutonomyStorePort, PolicyEvaluatorPort};

use crate::{
    app::contracts::{AutonomyDiagnosticsReader, StewardshipAutonomyReader},
    autonomy::{
        api::{AutonomyDecisionRequest, GrantDelegationScopeRequest},
        snapshot::{
            build_audit_event_snapshot, build_decision_snapshot, build_delegation_scope_snapshot,
            build_level_snapshot, AutonomyAuditEventSnapshot, AutonomyDecisionSnapshot,
            AutonomyLevelSnapshot, DelegationScopeSnapshot,
        },
    },
};

#[derive(Clone)]
pub(crate) struct AutonomyServiceDeps {
    pub autonomy: Arc<dyn AutonomyStorePort>,
    pub policy: Arc<dyn PolicyEvaluatorPort>,
}

#[async_trait]
impl StewardshipAutonomyReader for AutonomyService {
    async fn get_stewardship_autonomy_level(&self, workspace_id: &str) -> Result<AutonomyLevel> {
        self.deps
            .autonomy
            .get_workspace_autonomy_level(workspace_id)
            .await
    }
}

#[async_trait]
impl AutonomyDiagnosticsReader for AutonomyService {
    async fn inspect_latest_autonomy_decision_kind(
        &self,
        workspace_id: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .deps
            .autonomy
            .list_autonomy_audit_events(workspace_id, 1)
            .await?
            .pop()
            .and_then(|event| {
                event
                    .decision
                    .map(|decision| decision.kind.as_str().to_owned())
                    .or_else(|| Some(event.event_kind.as_str().to_owned()))
            }))
    }
}

#[derive(Clone)]
pub(crate) struct AutonomyService {
    deps: AutonomyServiceDeps,
}

impl AutonomyService {
    pub(crate) fn new(deps: AutonomyServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "autonomy"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (&self.deps.autonomy, &self.deps.policy);
        2
    }

    pub(crate) async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        let level = AutonomyLevel::from_str(level)?;
        let persisted = self
            .deps
            .autonomy
            .set_workspace_autonomy_level(workspace_id, level.clone())
            .await?;
        let audit = AutonomyAuditEvent::new(
            Uuid::new_v4(),
            workspace_id,
            AutonomyAuditEventKind::LevelSet,
            None,
            None,
            format!("workspace={workspace_id}; level={}", persisted.as_str()),
            OffsetDateTime::now_utc(),
        );
        self.deps
            .autonomy
            .record_autonomy_audit_event(audit)
            .await?;
        Ok(build_level_snapshot(workspace_id, persisted))
    }

    pub(crate) async fn get_workspace_autonomy_level(
        &self,
        workspace_id: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        let level = self
            .deps
            .autonomy
            .get_workspace_autonomy_level(workspace_id)
            .await?;
        Ok(build_level_snapshot(workspace_id, level))
    }

    pub(crate) async fn grant_delegation_scope(
        &self,
        request: GrantDelegationScopeRequest,
    ) -> Result<DelegationScopeSnapshot> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(&request.goal_id)?);
        let allowed_actions = request
            .allowed_actions
            .iter()
            .map(|action| AutonomyActionKind::from_str(action))
            .collect::<Result<Vec<_>>>()?;
        let scope = DelegationScope::new(
            DelegationScopeId(Uuid::new_v4()),
            request.workspace_id.clone(),
            goal_id,
            AutonomyLevel::from_str(&request.autonomy_level)?,
            allowed_actions,
            request.allowed_tools,
            request.allowed_channels,
            request.starts_at,
            request.expires_at,
            request.grant_reason,
        );
        let persisted = self.deps.autonomy.upsert_delegation_scope(scope).await?;
        let audit = AutonomyAuditEvent::new(
            Uuid::new_v4(),
            persisted.workspace_id.clone(),
            AutonomyAuditEventKind::DelegationGranted,
            Some(persisted.delegation_scope_id.clone()),
            None,
            format!(
                "workspace={}; goal={}; grant_reason={}",
                persisted.workspace_id, persisted.goal_id.0, persisted.grant_reason
            ),
            OffsetDateTime::now_utc(),
        );
        self.deps
            .autonomy
            .record_autonomy_audit_event(audit)
            .await?;
        build_delegation_scope_snapshot(persisted)
    }

    pub(crate) async fn revoke_delegation_scope(
        &self,
        scope_id: &str,
        reason: String,
    ) -> Result<Option<DelegationScopeSnapshot>> {
        let scope_id = DelegationScopeId(Uuid::parse_str(scope_id)?);
        let Some(mut scope) = self.deps.autonomy.get_delegation_scope(&scope_id).await? else {
            return Ok(None);
        };
        scope.revoke(reason, OffsetDateTime::now_utc());
        let persisted = self.deps.autonomy.upsert_delegation_scope(scope).await?;
        let audit = AutonomyAuditEvent::new(
            Uuid::new_v4(),
            persisted.workspace_id.clone(),
            AutonomyAuditEventKind::DelegationRevoked,
            Some(persisted.delegation_scope_id.clone()),
            None,
            format!(
                "workspace={}; goal={}; revoke_reason={}",
                persisted.workspace_id, persisted.goal_id.0, persisted.revoke_reason
            ),
            OffsetDateTime::now_utc(),
        );
        self.deps
            .autonomy
            .record_autonomy_audit_event(audit)
            .await?;
        build_delegation_scope_snapshot(persisted).map(Some)
    }

    pub(crate) async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<DelegationScopeSnapshot>> {
        let scopes = self
            .deps
            .autonomy
            .list_delegation_scopes(workspace_id, state.as_deref(), limit)
            .await?;
        scopes
            .into_iter()
            .map(build_delegation_scope_snapshot)
            .collect()
    }

    pub(crate) async fn decide_autonomy(
        &self,
        request: AutonomyDecisionRequest,
    ) -> Result<AutonomyDecisionSnapshot> {
        let now = OffsetDateTime::now_utc();
        let action_kind = AutonomyActionKind::from_str(&request.action_kind)?;
        let level = self
            .deps
            .autonomy
            .get_workspace_autonomy_level(&request.workspace_id)
            .await?;
        let scopes = if let Some(goal_id) = &request.goal_id {
            self.deps
                .autonomy
                .list_active_delegations_for_goal(
                    &StewardshipGoalId(Uuid::parse_str(goal_id)?),
                    now,
                )
                .await?
        } else {
            Vec::new()
        };

        let matching_scope = scopes.iter().find(|scope| {
            scope.covers_action(
                &action_kind,
                request.channel_adapter_id.as_deref(),
                request.tool_name.as_deref(),
                now,
            )
        });
        let decision = match level {
            AutonomyLevel::ObserveOnly => {
                AutonomyDecision::blocked(action_kind, "workspace autonomy is OBSERVE_ONLY", now)
            }
            AutonomyLevel::DraftOnly => {
                if action_kind == AutonomyActionKind::DraftResponse {
                    AutonomyDecision::draft_only(action_kind, "draft generation only", now)
                } else {
                    AutonomyDecision::blocked(action_kind, "workspace autonomy is DRAFT_ONLY", now)
                }
            }
            AutonomyLevel::AskBeforeAction => AutonomyDecision::requires_approval(
                action_kind,
                "workspace autonomy requires approval before action",
                now,
            ),
            AutonomyLevel::ScopedAutoAction => {
                if matching_scope.is_some() {
                    if action_kind == AutonomyActionKind::ToolExecution {
                        let Some(tool_name) = request.tool_name.as_deref() else {
                            return build_decision_snapshot(AutonomyDecision::blocked(
                                action_kind,
                                "autonomous tool execution requires tool name evidence",
                                now,
                            ));
                        };
                        let policy_decision = self
                            .deps
                            .policy
                            .evaluate_tool_request(ToolPolicyRequest::for_tool(
                                request.workspace_id.clone(),
                                request.session_id.as_deref().unwrap_or("autonomy"),
                                "autonomy",
                                tool_name,
                                1,
                            ))
                            .await?;
                        match policy_decision.outcome {
                            PolicyDecisionOutcome::Allow => AutonomyDecision::allowed(
                                action_kind,
                                "active delegation scope matched and tool policy allowed",
                                now,
                            ),
                            PolicyDecisionOutcome::RequireApproval => {
                                AutonomyDecision::requires_approval(
                                    action_kind,
                                    format!(
                                        "tool policy requires approval: {}",
                                        policy_decision.reason
                                    ),
                                    now,
                                )
                            }
                            PolicyDecisionOutcome::Deny => AutonomyDecision::blocked(
                                action_kind,
                                format!("tool policy denied action: {}", policy_decision.reason),
                                now,
                            ),
                        }
                    } else {
                        AutonomyDecision::allowed(
                            action_kind,
                            "active delegation scope matched",
                            now,
                        )
                    }
                } else {
                    AutonomyDecision::blocked(
                        action_kind,
                        "no active matching delegation scope; delegation may be missing, revoked, or expired",
                        now,
                    )
                }
            }
        };

        let event_kind = match decision.kind {
            AutonomyDecisionKind::Allowed | AutonomyDecisionKind::DraftOnly => {
                AutonomyAuditEventKind::DecisionRecorded
            }
            AutonomyDecisionKind::RequiresApproval => AutonomyAuditEventKind::ApprovalEscalated,
            AutonomyDecisionKind::Blocked => AutonomyAuditEventKind::ActionBlocked,
        };
        let audit = AutonomyAuditEvent::new(
            Uuid::new_v4(),
            request.workspace_id.clone(),
            event_kind,
            matching_scope.map(|scope| scope.delegation_scope_id.clone()),
            Some(decision.clone()),
            format!(
                "workspace={}; goal={}; session={}; channel={}; tool={}; delegation_scope={}; request_reason={}",
                request.workspace_id,
                request.goal_id.as_deref().unwrap_or(""),
                request.session_id.as_deref().unwrap_or(""),
                request.channel_adapter_id.as_deref().unwrap_or(""),
                request.tool_name.as_deref().unwrap_or(""),
                matching_scope
                    .map(|scope| scope.delegation_scope_id.0.to_string())
                    .unwrap_or_default(),
                request.reason
            ),
            now,
        );
        if let Err(error) = self.deps.autonomy.record_autonomy_audit_event(audit).await {
            return build_decision_snapshot(AutonomyDecision::blocked(
                decision.action_kind,
                format!("autonomy audit write failed: {error}"),
                now,
            ));
        }
        build_decision_snapshot(decision)
    }

    pub(crate) async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<AutonomyAuditEventSnapshot>> {
        let events = self
            .deps
            .autonomy
            .list_autonomy_audit_events(workspace_id, limit)
            .await?;
        events.into_iter().map(build_audit_event_snapshot).collect()
    }
}
