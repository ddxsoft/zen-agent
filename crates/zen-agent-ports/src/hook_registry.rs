use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use zen_agent_domain::{
    HookActionKind, HookAuditEvent, HookDefinition, HookDryRunMode, HookLifecycleEvent, HookName,
    HookState, HookTrustState,
};

pub const HOOK_AUDIT_QUERY_LIMIT_MAX: usize = 500;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetHookStateRequest {
    pub hook_name: HookName,
    pub state: HookState,
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookEligibilityRequest {
    pub lifecycle_event: HookLifecycleEvent,
    pub dry_run_mode: HookDryRunMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookLifecycleObservationRequest {
    pub lifecycle_event: HookLifecycleEvent,
    pub dry_run_mode: HookDryRunMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookAuditEventQuery {
    pub hook_name: Option<HookName>,
    pub lifecycle_event: Option<HookLifecycleEvent>,
    pub limit: usize,
}

impl HookAuditEventQuery {
    pub fn new(
        hook_name: Option<HookName>,
        lifecycle_event: Option<HookLifecycleEvent>,
        limit: usize,
    ) -> Result<Self> {
        if limit == 0 || limit > HOOK_AUDIT_QUERY_LIMIT_MAX {
            anyhow::bail!(
                "hook audit query limit must be between 1 and {HOOK_AUDIT_QUERY_LIMIT_MAX}"
            );
        }
        Ok(Self {
            hook_name,
            lifecycle_event,
            limit,
        })
    }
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

    pub fn from_definition_for_event(
        definition: HookDefinition,
        lifecycle_event: HookLifecycleEvent,
    ) -> Self {
        let matched = definition.lifecycle_events.contains(&lifecycle_event)
            && definition.state == HookState::Enabled
            && definition.trust_state == HookTrustState::Trusted
            && definition.action_kind.is_allowed_in_v0_6_4()
            && definition.blocked_reason.is_none();
        Self {
            hook_name: definition.hook_name.as_str().to_owned(),
            lifecycle_event: lifecycle_event.as_str().to_owned(),
            action_kind: definition.action_kind.as_str().to_owned(),
            state: definition.state.as_str().to_owned(),
            trust_state: definition.trust_state.as_str().to_owned(),
            matched,
            blocked_reason: definition.blocked_reason,
            side_effects: "none".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookDryRunProjectionSnapshot {
    pub lifecycle_event: String,
    pub dry_run_mode: String,
    pub matched_count: usize,
    pub eligible_count: usize,
    pub blocked_count: usize,
    pub skipped_count: usize,
    pub eligible_hook_names: Vec<String>,
    pub blocked_reasons: Vec<String>,
    pub side_effects: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookAuditEventSnapshot {
    pub audit_event_id: String,
    pub hook_name: String,
    pub lifecycle_event: String,
    pub source_kind: String,
    pub source_id: String,
    pub action_kind: String,
    pub state: String,
    pub trust_state: String,
    pub trust_policy_ref: Option<String>,
    pub matched: bool,
    pub blocked_reason: Option<String>,
    pub credential_ref_summaries: Vec<String>,
    pub redaction_marker: String,
    pub side_effects: Vec<String>,
    pub evidence_bytes: u32,
    pub observed_at: OffsetDateTime,
}

impl HookAuditEventSnapshot {
    pub fn from_event(event: &HookAuditEvent) -> Self {
        Self {
            audit_event_id: event.audit_event_id.0.to_string(),
            hook_name: event.hook_name.as_str().to_owned(),
            lifecycle_event: event.lifecycle_event.as_str().to_owned(),
            source_kind: event.source_kind.as_str().to_owned(),
            source_id: event.source_id.clone(),
            action_kind: event.action_kind.as_str().to_owned(),
            state: event.state.as_str().to_owned(),
            trust_state: event.trust_state.as_str().to_owned(),
            trust_policy_ref: event.trust_policy_ref.clone(),
            matched: event.matched,
            blocked_reason: event.blocked_reason.clone(),
            credential_ref_summaries: event.credential_ref_summaries.clone(),
            redaction_marker: event.redaction_marker.clone(),
            side_effects: event.side_effects.clone(),
            evidence_bytes: event.evidence_bytes,
            observed_at: event.observed_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookLifecycleObservationSnapshot {
    pub lifecycle_event: String,
    pub observed_count: usize,
    pub matched_count: usize,
    pub blocked_count: usize,
    pub skipped_count: usize,
    pub audit_events: Vec<HookAuditEventSnapshot>,
    pub side_effects: Vec<String>,
}

impl HookLifecycleObservationSnapshot {
    pub fn from_audit_events(
        lifecycle_event: HookLifecycleEvent,
        audit_events: Vec<HookAuditEventSnapshot>,
        total_hooks: usize,
    ) -> Self {
        let observed_count = audit_events.len();
        let matched_count = audit_events.iter().filter(|event| event.matched).count();
        let blocked_count = audit_events
            .iter()
            .filter(|event| event.blocked_reason.is_some())
            .count();
        let skipped_count = total_hooks.saturating_sub(observed_count);
        let mut side_effects = audit_events
            .iter()
            .flat_map(|event| event.side_effects.clone())
            .collect::<Vec<_>>();
        side_effects.sort();
        side_effects.dedup();
        if side_effects.is_empty() {
            side_effects.push("none".to_owned());
        }
        Self {
            lifecycle_event: lifecycle_event.as_str().to_owned(),
            observed_count,
            matched_count,
            blocked_count,
            skipped_count,
            audit_events,
            side_effects,
        }
    }
}

impl HookDryRunProjectionSnapshot {
    pub fn from_eligibility(
        lifecycle_event: HookLifecycleEvent,
        dry_run_mode: HookDryRunMode,
        eligibility: Vec<HookEligibilitySnapshot>,
        total_hooks: usize,
    ) -> Self {
        let eligible_hook_names = eligibility
            .iter()
            .filter(|item| item.matched)
            .map(|item| item.hook_name.clone())
            .collect::<Vec<_>>();
        let mut blocked_reasons = eligibility
            .iter()
            .filter_map(|item| item.blocked_reason.clone())
            .collect::<Vec<_>>();
        blocked_reasons.sort();
        blocked_reasons.dedup();
        let matched_count = eligibility.len();
        let eligible_count = eligible_hook_names.len();
        let blocked_count = matched_count.saturating_sub(eligible_count);
        let skipped_count = total_hooks.saturating_sub(matched_count);
        Self {
            lifecycle_event: lifecycle_event.as_str().to_owned(),
            dry_run_mode: dry_run_mode.as_str().to_owned(),
            matched_count,
            eligible_count,
            blocked_count,
            skipped_count,
            eligible_hook_names,
            blocked_reasons,
            side_effects: "none".to_owned(),
        }
    }
}

#[async_trait]
pub trait HookRegistryPort: Send + Sync {
    async fn list_hook_definitions(&self) -> Result<Vec<HookDefinition>>;

    async fn get_hook_definition(&self, name: &HookName) -> Result<Option<HookDefinition>>;

    async fn upsert_hook_definition(&self, definition: HookDefinition) -> Result<HookDefinition>;

    async fn set_hook_state(&self, request: SetHookStateRequest) -> Result<Option<HookDefinition>>;

    async fn lifecycle_readiness(
        &self,
        query: HookLifecycleReadinessQuery,
    ) -> Result<HookLifecycleReadinessSnapshot>;

    async fn evaluate_eligibility(
        &self,
        request: HookEligibilityRequest,
    ) -> Result<Vec<HookEligibilitySnapshot>>;

    async fn dry_run_lifecycle(
        &self,
        request: HookEligibilityRequest,
    ) -> Result<HookDryRunProjectionSnapshot>;
}

#[async_trait]
pub trait HookAuditPort: Send + Sync {
    async fn record_hook_audit_event(&self, event: HookAuditEvent) -> Result<()>;

    async fn list_hook_audit_events(
        &self,
        query: HookAuditEventQuery,
    ) -> Result<Vec<HookAuditEvent>>;
}

#[async_trait]
pub trait HookLifecycleObserverPort: Send + Sync {
    async fn observe_lifecycle_event(
        &self,
        request: HookLifecycleObservationRequest,
    ) -> Result<HookLifecycleObservationSnapshot>;
}
