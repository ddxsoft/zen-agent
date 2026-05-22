use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use zen_agent_domain::{
    HookActionKind, HookDefinition, HookDryRunMode, HookLifecycleEvent, HookName, HookState,
    HookTrustState,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookLifecycleReadinessQuery {
    pub dry_run_mode: HookDryRunMode,
}

impl Default for HookLifecycleReadinessQuery {
    fn default() -> Self {
        Self {
            dry_run_mode: HookDryRunMode::InspectOnly,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookLifecycleReadinessSnapshot {
    pub total_count: usize,
    pub enabled_count: usize,
    pub disabled_count: usize,
    pub blocked_count: usize,
    pub setup_needed_count: usize,
    pub audit_only_count: usize,
    pub external_execution_blocked_count: usize,
    pub trusted_count: usize,
    pub needs_review_count: usize,
    pub trust_blocked_count: usize,
    pub unknown_trust_count: usize,
    pub supported_lifecycle_events: Vec<String>,
    pub blocked_reasons: Vec<String>,
    pub side_effects: String,
}

impl HookLifecycleReadinessSnapshot {
    pub fn from_definitions(definitions: Vec<HookDefinition>) -> Self {
        let blocked_reasons = definitions
            .iter()
            .filter_map(|hook| hook.blocked_reason.clone())
            .collect::<Vec<_>>();
        Self {
            total_count: definitions.len(),
            enabled_count: definitions
                .iter()
                .filter(|hook| hook.state == HookState::Enabled)
                .count(),
            disabled_count: definitions
                .iter()
                .filter(|hook| hook.state == HookState::Disabled)
                .count(),
            blocked_count: definitions
                .iter()
                .filter(|hook| hook.state == HookState::Blocked)
                .count(),
            setup_needed_count: definitions
                .iter()
                .filter(|hook| hook.state == HookState::SetupNeeded)
                .count(),
            audit_only_count: definitions
                .iter()
                .filter(|hook| hook.action_kind == HookActionKind::AuditOnly)
                .count(),
            external_execution_blocked_count: definitions
                .iter()
                .filter(|hook| !hook.action_kind.is_allowed_in_v0_6_4())
                .count(),
            trusted_count: definitions
                .iter()
                .filter(|hook| hook.trust_state == HookTrustState::Trusted)
                .count(),
            needs_review_count: definitions
                .iter()
                .filter(|hook| hook.trust_state == HookTrustState::NeedsReview)
                .count(),
            trust_blocked_count: definitions
                .iter()
                .filter(|hook| hook.trust_state == HookTrustState::Blocked)
                .count(),
            unknown_trust_count: definitions
                .iter()
                .filter(|hook| hook.trust_state == HookTrustState::Unknown)
                .count(),
            supported_lifecycle_events: HookLifecycleEvent::all()
                .iter()
                .map(|event| event.as_str().to_owned())
                .collect(),
            blocked_reasons,
            side_effects: "none".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookEligibilityRequest {
    pub lifecycle_event: HookLifecycleEvent,
    pub dry_run_mode: HookDryRunMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookEligibilitySnapshot {
    pub hook_name: String,
    pub lifecycle_event: String,
    pub action_kind: String,
    pub state: String,
    pub trust_state: String,
    pub matched: bool,
    pub blocked_reason: Option<String>,
    pub side_effects: String,
}

impl HookEligibilitySnapshot {
    pub fn from_definition(definition: HookDefinition) -> Self {
        let lifecycle_event = definition
            .lifecycle_events
            .first()
            .map(|event| event.as_str().to_owned())
            .unwrap_or_else(|| "unknown".to_owned());
        Self {
            hook_name: definition.hook_name.as_str().to_owned(),
            lifecycle_event,
            action_kind: definition.action_kind.as_str().to_owned(),
            state: definition.state.as_str().to_owned(),
            trust_state: definition.trust_state.as_str().to_owned(),
            matched: definition.state == HookState::Enabled
                && definition.action_kind.is_allowed_in_v0_6_4(),
            blocked_reason: definition.blocked_reason,
            side_effects: "none".to_owned(),
        }
    }
}

#[async_trait]
pub trait HookRegistryPort: Send + Sync {
    async fn list_hook_definitions(&self) -> Result<Vec<HookDefinition>>;

    async fn get_hook_definition(&self, name: &HookName) -> Result<Option<HookDefinition>>;

    async fn lifecycle_readiness(
        &self,
        query: HookLifecycleReadinessQuery,
    ) -> Result<HookLifecycleReadinessSnapshot>;

    async fn evaluate_eligibility(
        &self,
        request: HookEligibilityRequest,
    ) -> Result<Vec<HookEligibilitySnapshot>>;
}
