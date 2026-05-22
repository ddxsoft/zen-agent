use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::{
    CredentialScope, ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
    ExternalSourceTrustReadinessState, HookActionKind, HookAuditEvent, HookDefinition,
    HookDryRunMode, HookLifecycleEvent, HookName, HookSourceKind, HookState, HookTrustState,
};
use zen_agent_ports::{
    ExternalSourceTrustPolicyStorePort, HookAuditEventQuery, HookAuditEventSnapshot, HookAuditPort,
    HookDryRunProjectionSnapshot, HookEligibilityRequest, HookLifecycleObservationRequest,
    HookLifecycleObservationSnapshot, HookLifecycleObserverPort, HookRegistryPort,
    SetHookStateRequest,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookDefinitionAppSnapshot {
    pub hook_name: String,
    pub source_kind: HookSourceKind,
    pub source_id: String,
    pub lifecycle_events: Vec<HookLifecycleEvent>,
    pub action_kind: HookActionKind,
    pub state: HookState,
    pub trust_state: HookTrustState,
    pub trust_policy_ref: Option<String>,
    pub credential_ref_summaries: Vec<String>,
    pub blocked_reason: Option<String>,
    pub redaction_marker: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookDiagnosticsSnapshot {
    pub total_count: usize,
    pub enabled_count: usize,
    pub disabled_count: usize,
    pub blocked_count: usize,
    pub external_action_count: usize,
    pub lifecycle_events: Vec<String>,
    pub blocked_reasons: Vec<String>,
    pub definitions: Vec<HookDefinitionAppSnapshot>,
    pub latest_dry_run_projection: Option<HookDryRunProjectionSnapshot>,
    pub side_effects: String,
    pub redaction_marker: String,
}

pub fn build_hook_definition_snapshot(definition: &HookDefinition) -> HookDefinitionAppSnapshot {
    HookDefinitionAppSnapshot {
        hook_name: definition.hook_name.as_str().to_owned(),
        source_kind: definition.source_kind,
        source_id: definition.source_id.clone(),
        lifecycle_events: definition.lifecycle_events.clone(),
        action_kind: definition.action_kind,
        state: definition.state,
        trust_state: definition.trust_state,
        trust_policy_ref: definition.trust_policy_ref.clone(),
        credential_ref_summaries: definition
            .credential_refs
            .iter()
            .map(|reference| reference.redacted())
            .collect(),
        blocked_reason: definition.blocked_reason.clone(),
        redaction_marker: "credential_refs_redacted".to_owned(),
        created_at: definition.created_at,
        updated_at: definition.updated_at,
    }
}

pub fn build_hook_diagnostics_snapshot(
    definitions: Vec<HookDefinition>,
    latest_dry_run_projection: Option<HookDryRunProjectionSnapshot>,
) -> HookDiagnosticsSnapshot {
    let enabled_count = definitions
        .iter()
        .filter(|definition| definition.state == HookState::Enabled)
        .count();
    let disabled_count = definitions
        .iter()
        .filter(|definition| definition.state == HookState::Disabled)
        .count();
    let blocked_count = definitions
        .iter()
        .filter(|definition| {
            definition.state == HookState::Blocked || definition.blocked_reason.is_some()
        })
        .count();
    let external_action_count = definitions
        .iter()
        .filter(|definition| !definition.action_kind.is_allowed_in_v0_6_4())
        .count();
    let mut lifecycle_events = definitions
        .iter()
        .flat_map(|definition| {
            definition
                .lifecycle_events
                .iter()
                .map(|event| event.as_str())
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    lifecycle_events.sort();
    lifecycle_events.dedup();
    let mut blocked_reasons = definitions
        .iter()
        .filter_map(|definition| definition.blocked_reason.clone())
        .collect::<Vec<_>>();
    blocked_reasons.sort();
    blocked_reasons.dedup();
    let definitions = definitions
        .iter()
        .map(build_hook_definition_snapshot)
        .collect::<Vec<_>>();

    HookDiagnosticsSnapshot {
        total_count: definitions.len(),
        enabled_count,
        disabled_count,
        blocked_count,
        external_action_count,
        lifecycle_events,
        blocked_reasons,
        definitions,
        latest_dry_run_projection,
        side_effects: "none".to_owned(),
        redaction_marker: "credential_refs_redacted".to_owned(),
    }
}

#[derive(Clone)]
pub struct HookAppService {
    registry: Arc<dyn HookRegistryPort>,
    audit: Option<Arc<dyn HookAuditPort>>,
    external_source_trust: Option<Arc<dyn ExternalSourceTrustPolicyStorePort>>,
}

impl HookAppService {
    pub fn new(registry: Arc<dyn HookRegistryPort>) -> Self {
        Self {
            registry,
            audit: None,
            external_source_trust: None,
        }
    }

    pub fn new_with_audit_and_trust(
        registry: Arc<dyn HookRegistryPort>,
        audit: Arc<dyn HookAuditPort>,
        external_source_trust: Arc<dyn ExternalSourceTrustPolicyStorePort>,
    ) -> Self {
        Self {
            registry,
            audit: Some(audit),
            external_source_trust: Some(external_source_trust),
        }
    }

    pub async fn list_diagnostics(&self) -> Result<HookDiagnosticsSnapshot> {
        let definitions = self.registry.list_hook_definitions().await?;
        Ok(build_hook_diagnostics_snapshot(definitions, None))
    }

    pub async fn inspect_hook(
        &self,
        hook_name: HookName,
    ) -> Result<Option<HookDefinitionAppSnapshot>> {
        Ok(self
            .registry
            .get_hook_definition(&hook_name)
            .await?
            .as_ref()
            .map(build_hook_definition_snapshot))
    }

    pub async fn set_hook_enabled(
        &self,
        hook_name: HookName,
        enabled: bool,
    ) -> Result<Option<HookDefinitionAppSnapshot>> {
        let request = SetHookStateRequest {
            hook_name,
            state: if enabled {
                HookState::Enabled
            } else {
                HookState::Disabled
            },
            reason_code: if enabled {
                None
            } else {
                Some("hook.disabled_by_operator".to_owned())
            },
        };
        Ok(self
            .registry
            .set_hook_state(request)
            .await?
            .as_ref()
            .map(build_hook_definition_snapshot))
    }

    pub async fn dry_run_lifecycle(
        &self,
        lifecycle_event: HookLifecycleEvent,
    ) -> Result<HookDiagnosticsSnapshot> {
        let definitions = self.registry.list_hook_definitions().await?;
        let projection = self
            .registry
            .dry_run_lifecycle(HookEligibilityRequest {
                lifecycle_event,
                dry_run_mode: HookDryRunMode::InspectOnly,
            })
            .await?;
        Ok(build_hook_diagnostics_snapshot(
            definitions,
            Some(projection),
        ))
    }

    pub async fn list_hook_audit_events(
        &self,
        query: HookAuditEventQuery,
    ) -> Result<Vec<HookAuditEventSnapshot>> {
        let audit = self
            .audit
            .as_ref()
            .ok_or_else(|| anyhow!("hook audit port is not configured"))?;
        Ok(audit
            .list_hook_audit_events(query)
            .await?
            .iter()
            .map(HookAuditEventSnapshot::from_event)
            .collect())
    }

    pub async fn observe_lifecycle_event(
        &self,
        request: HookLifecycleObservationRequest,
    ) -> Result<HookLifecycleObservationSnapshot> {
        self.observe_lifecycle_event_inner(request).await
    }

    async fn observe_lifecycle_event_inner(
        &self,
        request: HookLifecycleObservationRequest,
    ) -> Result<HookLifecycleObservationSnapshot> {
        let audit = self
            .audit
            .as_ref()
            .ok_or_else(|| anyhow!("hook audit port is not configured"))?;
        let definitions = self.registry.list_hook_definitions().await?;
        let total_hooks = definitions.len();
        let mut audit_snapshots = Vec::new();
        for definition in definitions.into_iter().filter(|definition| {
            definition
                .lifecycle_events
                .contains(&request.lifecycle_event)
        }) {
            let trust = self.resolve_trust_decision(&definition).await?;
            let blocked_reason =
                definition_blocked_reason(&definition).or(trust.blocked_reason.clone());
            let event = HookAuditEvent::new(
                definition.hook_id.clone(),
                definition.hook_name.clone(),
                request.lifecycle_event,
                definition.source_kind,
                definition.source_id.clone(),
                definition.action_kind,
                definition.state,
                trust.trust_state,
                trust.trust_policy_ref.clone(),
                true,
                blocked_reason,
                definition
                    .credential_refs
                    .iter()
                    .map(|reference| reference.redacted())
                    .collect(),
                trust.redaction_marker.clone(),
                trust.side_effects.clone(),
                0,
            )?;
            audit.record_hook_audit_event(event.clone()).await?;
            audit_snapshots.push(HookAuditEventSnapshot::from_event(&event));
        }
        Ok(HookLifecycleObservationSnapshot::from_audit_events(
            request.lifecycle_event,
            audit_snapshots,
            total_hooks,
        ))
    }

    async fn resolve_trust_decision(
        &self,
        definition: &HookDefinition,
    ) -> Result<HookTrustDecision> {
        let mut side_effects = vec!["none".to_owned()];
        if !definition.action_kind.is_allowed_in_v0_6_4() {
            side_effects = vec!["hook.action.execution_deferred".to_owned()];
        }
        if !is_external_hook_source(definition.source_kind) {
            return Ok(HookTrustDecision {
                trust_state: definition.trust_state,
                trust_policy_ref: definition.trust_policy_ref.clone(),
                blocked_reason: hook_trust_state_blocked_reason(definition.trust_state),
                redaction_marker: "credential_refs_redacted".to_owned(),
                side_effects,
            });
        }

        let trust_store = self
            .external_source_trust
            .as_ref()
            .ok_or_else(|| anyhow!("external source trust policy store is not configured"))?;
        let source_id = ExternalSourceId::new(definition.source_id.clone())?;
        let Some(policy) = trust_store
            .get_trust_policy_for_source(ExternalSourceKind::Hook, &source_id)
            .await?
        else {
            return Ok(HookTrustDecision {
                trust_state: HookTrustState::Blocked,
                trust_policy_ref: definition.trust_policy_ref.clone(),
                blocked_reason: Some("hook.trust_policy.missing".to_owned()),
                redaction_marker: "credential_refs_redacted".to_owned(),
                side_effects,
            });
        };

        let credential_scope_denied = hook_credential_scope(definition.source_kind)
            .filter(|_| !definition.credential_refs.is_empty())
            .is_some_and(|scope| !policy.allows_credential_scope(scope));
        if credential_scope_denied {
            return Ok(HookTrustDecision::from_policy(
                &policy,
                HookTrustState::Blocked,
                Some("hook.credential_scope.unknown".to_owned()),
                side_effects,
            ));
        }
        let (trust_state, blocked_reason) = match policy.readiness_state {
            ExternalSourceTrustReadinessState::Trusted => (HookTrustState::Trusted, None),
            ExternalSourceTrustReadinessState::NeedsReview => (
                HookTrustState::Unknown,
                Some("hook.trust_policy.unknown".to_owned()),
            ),
            ExternalSourceTrustReadinessState::Blocked => (
                HookTrustState::Blocked,
                Some("hook.trust_policy.blocked".to_owned()),
            ),
        };
        Ok(HookTrustDecision::from_policy(
            &policy,
            trust_state,
            blocked_reason,
            side_effects,
        ))
    }
}

#[async_trait]
impl HookLifecycleObserverPort for HookAppService {
    async fn observe_lifecycle_event(
        &self,
        request: HookLifecycleObservationRequest,
    ) -> Result<HookLifecycleObservationSnapshot> {
        self.observe_lifecycle_event_inner(request).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HookTrustDecision {
    trust_state: HookTrustState,
    trust_policy_ref: Option<String>,
    blocked_reason: Option<String>,
    redaction_marker: String,
    side_effects: Vec<String>,
}

impl HookTrustDecision {
    fn from_policy(
        policy: &ExternalSourceTrustPolicy,
        trust_state: HookTrustState,
        blocked_reason: Option<String>,
        side_effects: Vec<String>,
    ) -> Self {
        Self {
            trust_state,
            trust_policy_ref: Some(policy.source_id.as_str().to_owned()),
            blocked_reason,
            redaction_marker: policy
                .redaction_policy_ref
                .clone()
                .unwrap_or_else(|| "credential_refs_redacted".to_owned()),
            side_effects,
        }
    }
}

fn is_external_hook_source(source_kind: HookSourceKind) -> bool {
    matches!(
        source_kind,
        HookSourceKind::Plugin
            | HookSourceKind::SkillPackage
            | HookSourceKind::Mcp
            | HookSourceKind::External
    )
}

fn hook_credential_scope(source_kind: HookSourceKind) -> Option<CredentialScope> {
    match source_kind {
        HookSourceKind::Plugin | HookSourceKind::SkillPackage | HookSourceKind::External => {
            Some(CredentialScope::Plugin)
        }
        HookSourceKind::Mcp => Some(CredentialScope::Mcp),
        HookSourceKind::Service | HookSourceKind::Config => None,
    }
}

fn hook_trust_state_blocked_reason(trust_state: HookTrustState) -> Option<String> {
    match trust_state {
        HookTrustState::Trusted => None,
        HookTrustState::NeedsReview => Some("hook.trust_state.needs_review".to_owned()),
        HookTrustState::Blocked => Some("hook.trust_state.blocked".to_owned()),
        HookTrustState::Unknown => Some("hook.trust_state.unknown".to_owned()),
    }
}

fn definition_blocked_reason(definition: &HookDefinition) -> Option<String> {
    definition
        .blocked_reason
        .clone()
        .or_else(|| match definition.state {
            HookState::Enabled => None,
            HookState::Disabled => Some("hook.disabled_by_operator".to_owned()),
            HookState::Blocked => Some("hook.state.blocked".to_owned()),
            HookState::SetupNeeded => Some("hook.setup_needed".to_owned()),
        })
}
