use std::{collections::BTreeSet, error::Error, fmt};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;

use crate::SourceSequenceRange;

pub const SEMANTIC_RENDER_SCHEMA_REVISION: u16 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedFactSeed {
    pub stable_key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedReferenceSeed {
    pub stable_key: String,
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticRenderInput {
    pub schema_revision: u16,
    pub source_range: SourceSequenceRange,
    pub goal: Option<SanitizedFactSeed>,
    pub constraints: Vec<SanitizedFactSeed>,
    pub decisions: Vec<SanitizedFactSeed>,
    pub completed_work: Vec<SanitizedFactSeed>,
    pub remaining_work: Vec<SanitizedFactSeed>,
    pub material_outcomes: Vec<SanitizedFactSeed>,
    pub errors_and_risks: Vec<SanitizedFactSeed>,
    pub durable_references: Vec<SanitizedReferenceSeed>,
}

impl SemanticRenderInput {
    pub fn validate(&self) -> Result<(), SemanticFoldContractError> {
        if self.schema_revision != SEMANTIC_RENDER_SCHEMA_REVISION
            || self.source_range.validate().is_err()
        {
            return Err(SemanticFoldContractError::InvalidInput);
        }
        let mut keys = BTreeSet::new();
        let mut count = 0usize;
        if let Some(goal) = &self.goal {
            validate_seed(&goal.stable_key, &goal.value)?;
            keys.insert(goal.stable_key.as_str());
            count += 1;
        }
        for section in [
            self.constraints.as_slice(),
            self.decisions.as_slice(),
            self.completed_work.as_slice(),
            self.remaining_work.as_slice(),
            self.material_outcomes.as_slice(),
            self.errors_and_risks.as_slice(),
        ] {
            validate_sorted_facts(section, &mut keys)?;
            count = count
                .checked_add(section.len())
                .ok_or(SemanticFoldContractError::ArithmeticOverflow)?;
        }
        let mut previous = None;
        for reference in &self.durable_references {
            validate_seed(&reference.stable_key, &reference.reference)?;
            if previous.is_some_and(|key: &str| key >= reference.stable_key.as_str())
                || !keys.insert(reference.stable_key.as_str())
            {
                return Err(SemanticFoldContractError::InvalidInput);
            }
            previous = Some(reference.stable_key.as_str());
            count = count
                .checked_add(1)
                .ok_or(SemanticFoldContractError::ArithmeticOverflow)?;
        }
        if count == 0 {
            return Err(SemanticFoldContractError::InvalidInput);
        }
        Ok(())
    }
}

fn validate_sorted_facts<'a>(
    values: &'a [SanitizedFactSeed],
    keys: &mut BTreeSet<&'a str>,
) -> Result<(), SemanticFoldContractError> {
    let mut previous = None;
    for value in values {
        validate_seed(&value.stable_key, &value.value)?;
        if previous.is_some_and(|key: &str| key >= value.stable_key.as_str())
            || !keys.insert(value.stable_key.as_str())
        {
            return Err(SemanticFoldContractError::InvalidInput);
        }
        previous = Some(value.stable_key.as_str());
    }
    Ok(())
}

fn validate_seed(key: &str, value: &str) -> Result<(), SemanticFoldContractError> {
    if key.trim().is_empty()
        || value.trim().is_empty()
        || key.len() > 256
        || value.len() > 256
        || key.chars().any(char::is_control)
        || value.chars().any(char::is_control)
    {
        return Err(SemanticFoldContractError::InvalidInput);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticRenderOutput {
    pub schema_revision: u16,
    pub summary: String,
}

impl SemanticRenderOutput {
    pub fn validate_shape(&self) -> Result<(), SemanticFoldContractError> {
        if self.schema_revision != SEMANTIC_RENDER_SCHEMA_REVISION || self.summary.trim().is_empty()
        {
            return Err(SemanticFoldContractError::InvalidOutput);
        }
        Ok(())
    }
}

macro_rules! canonical_enum {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: [Self; canonical_enum!(@count $($variant),+)] = [$(Self::$variant),+];
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $value),+ }
            }
            pub fn parse_canonical(value: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|candidate| candidate.as_str() == value)
            }
        }
    };
    (@count $($variant:ident),+) => { <[()]>::len(&[$(canonical_enum!(@unit $variant)),+]) };
    (@unit $variant:ident) => { () };
}

canonical_enum!(SemanticFactClassification {
    Shareable => "shareable", Personal => "personal", Confidential => "confidential",
    Secret => "secret", Unknown => "unknown"
});
canonical_enum!(SemanticDataClass {
    ShareableFact => "shareable_fact", DurableReference => "durable_reference"
});
canonical_enum!(SemanticPolicyDecision { Allow => "allow", Deny => "deny" });
canonical_enum!(SemanticCostState {
    Estimated => "estimated", MissingUsage => "missing_usage", UnknownRate => "unknown_rate",
    UnsupportedCurrency => "unsupported_currency", Overflow => "overflow"
});
canonical_enum!(SemanticFoldRuntimeMode { Disabled => "disabled", Canary => "canary" });
canonical_enum!(SemanticFoldAttemptState {
    NotEvaluated => "not_evaluated", PreflightDenied => "preflight_denied",
    Succeeded => "succeeded", FellBack => "fell_back"
});
canonical_enum!(SemanticFoldFallbackReason {
    Disabled => "disabled",
    WorkspaceNotAllowlisted => "workspace_not_allowlisted",
    RouteNotAllowlisted => "route_not_allowlisted",
    RouteDrift => "route_drift",
    PolicyMissing => "policy_missing",
    PolicyMismatch => "policy_mismatch",
    ClassificationDenied => "classification_denied",
    SanitizerUncertain => "sanitizer_uncertain",
    InputOversize => "input_oversize",
    InputUnitsExceeded => "input_units_exceeded",
    FinalGuardBlocked => "final_guard_blocked",
    BreakerOpen => "breaker_open",
    DuplicateCandidate => "duplicate_candidate",
    BreakerStoreReadFailed => "breaker_store_read_failed",
    BreakerStoreWriteFailed => "breaker_store_write_failed",
    Timeout => "timeout",
    ProviderFailure => "provider_failure",
    InvalidSchema => "invalid_schema",
    EmptySummary => "empty_summary",
    OutputOversize => "output_oversize",
    SecretLikeOutput => "secret_like_output",
    PayloadShapedOutput => "payload_shaped_output",
    UnexpectedToolCall => "unexpected_tool_call",
    RangeDrift => "range_drift",
    CandidateInvalid => "candidate_invalid",
    NoMeasurableBenefit => "no_measurable_benefit"
});
canonical_enum!(SemanticFoldBreakerState {
    Closed => "closed", Open => "open", HalfOpen => "half_open",
    OperatorDisabled => "operator_disabled"
});
canonical_enum!(SemanticFoldBreakerReason {
    Timeout => "timeout", ProviderFailure => "provider_failure", UnsafeOutput => "unsafe_output",
    OutputOversize => "output_oversize", UnexpectedToolCall => "unexpected_tool_call",
    ConsecutiveFailures => "consecutive_failures", OperatorDisabled => "operator_disabled"
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticFoldBreakerRecord {
    pub workspace_id: String,
    pub route_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub data_processing_policy_id: String,
    pub data_processing_policy_revision: u16,
    pub state: SemanticFoldBreakerState,
    pub reason: Option<SemanticFoldBreakerReason>,
    pub consecutive_failures: u32,
    pub opened_at: Option<OffsetDateTime>,
    pub half_open_probe_started_at: Option<OffsetDateTime>,
    pub updated_at: OffsetDateTime,
}

impl SemanticFoldBreakerRecord {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        workspace_id: impl Into<String>,
        route_id: impl Into<String>,
        provider_id: impl Into<String>,
        model_id: impl Into<String>,
        data_processing_policy_id: impl Into<String>,
        data_processing_policy_revision: u16,
        enabled: bool,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            route_id: route_id.into(),
            provider_id: provider_id.into(),
            model_id: model_id.into(),
            data_processing_policy_id: data_processing_policy_id.into(),
            data_processing_policy_revision,
            state: if enabled {
                SemanticFoldBreakerState::Closed
            } else {
                SemanticFoldBreakerState::OperatorDisabled
            },
            reason: None,
            consecutive_failures: 0,
            opened_at: None,
            half_open_probe_started_at: None,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<(), SemanticFoldContractError> {
        if self.workspace_id.trim().is_empty()
            || self.route_id.trim().is_empty()
            || self.provider_id.trim().is_empty()
            || self.model_id.trim().is_empty()
            || self.data_processing_policy_id.trim().is_empty()
            || self.data_processing_policy_revision == 0
        {
            return Err(SemanticFoldContractError::InvalidBreaker);
        }
        let valid = match self.state {
            SemanticFoldBreakerState::Closed => {
                self.reason.is_none()
                    && self.opened_at.is_none()
                    && self.half_open_probe_started_at.is_none()
            }
            SemanticFoldBreakerState::Open => {
                self.reason.is_some()
                    && self.consecutive_failures > 0
                    && self.opened_at.is_some()
                    && self.half_open_probe_started_at.is_none()
                    && self.opened_at.is_none_or(|at| at <= self.updated_at)
            }
            SemanticFoldBreakerState::HalfOpen => {
                self.reason.is_some()
                    && self.consecutive_failures > 0
                    && self
                        .opened_at
                        .zip(self.half_open_probe_started_at)
                        .is_some_and(|(opened, probe)| opened <= probe && probe <= self.updated_at)
            }
            SemanticFoldBreakerState::OperatorDisabled => {
                self.reason.is_none()
                    && self.consecutive_failures == 0
                    && self.opened_at.is_none()
                    && self.half_open_probe_started_at.is_none()
            }
        };
        if valid {
            Ok(())
        } else {
            Err(SemanticFoldContractError::InvalidBreaker)
        }
    }

    pub fn same_identity(&self, other: &Self) -> bool {
        self.workspace_id == other.workspace_id
            && self.route_id == other.route_id
            && self.provider_id == other.provider_id
            && self.model_id == other.model_id
            && self.data_processing_policy_id == other.data_processing_policy_id
            && self.data_processing_policy_revision == other.data_processing_policy_revision
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticFoldPolicy {
    pub outbound_input_max_bytes: usize,
    pub outbound_input_max_units: u32,
    pub seed_max_bytes: usize,
    pub summary_max_bytes: usize,
    pub summary_max_units: u32,
    pub semantic_response_reserve_units: u32,
    pub projection_max_bytes: usize,
    pub projection_max_units: u32,
    pub timeout_ms: u64,
    pub breaker_failure_threshold: u32,
    pub breaker_cooldown_seconds: u64,
    pub max_attempts_per_invocation_candidate: u8,
}

impl SemanticFoldPolicy {
    pub const fn v0192_canary() -> Self {
        Self {
            outbound_input_max_bytes: 8192,
            outbound_input_max_units: 2048,
            seed_max_bytes: 256,
            summary_max_bytes: 2048,
            summary_max_units: 512,
            semantic_response_reserve_units: 640,
            projection_max_bytes: 4096,
            projection_max_units: 1024,
            timeout_ms: 15_000,
            breaker_failure_threshold: 3,
            breaker_cooldown_seconds: 60,
            max_attempts_per_invocation_candidate: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticRouteAllowlistEntry {
    pub route_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub data_processing_policy_id: String,
    pub data_processing_policy_revision: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticRouteIdentity {
    pub route_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub data_processing_policy_id: String,
    pub data_processing_policy_revision: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SemanticFoldRuntimeConfig {
    pub enabled: bool,
    pub kill_switch: bool,
    pub workspace_allowlist: Vec<String>,
    pub route_allowlist: Vec<SemanticRouteAllowlistEntry>,
}

impl SemanticFoldRuntimeConfig {
    pub fn validate(&self) -> Result<(), SemanticFoldContractError> {
        if !self.enabled {
            return Ok(());
        }
        if self.workspace_allowlist.is_empty() || self.route_allowlist.is_empty() {
            return Err(SemanticFoldContractError::InvalidRuntimeConfig);
        }
        let mut workspaces = BTreeSet::new();
        for workspace in &self.workspace_allowlist {
            if !is_exact_runtime_value(workspace) || !workspaces.insert(workspace.as_str()) {
                return Err(SemanticFoldContractError::InvalidRuntimeConfig);
            }
        }
        let mut routes = BTreeSet::new();
        for route in &self.route_allowlist {
            if !is_exact_runtime_value(&route.route_id)
                || !is_exact_runtime_value(&route.provider_id)
                || !is_exact_runtime_value(&route.model_id)
                || !is_exact_runtime_value(&route.data_processing_policy_id)
                || route.data_processing_policy_revision != SEMANTIC_RENDER_SCHEMA_REVISION
                || !routes.insert((
                    route.route_id.as_str(),
                    route.provider_id.as_str(),
                    route.model_id.as_str(),
                    route.data_processing_policy_id.as_str(),
                    route.data_processing_policy_revision,
                ))
            {
                return Err(SemanticFoldContractError::InvalidRuntimeConfig);
            }
        }
        Ok(())
    }
}

fn is_exact_runtime_value(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && !value.chars().any(char::is_control)
        && !value
            .chars()
            .any(|character| matches!(character, '*' | '?' | '[' | ']'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticFoldRuntimeInput<'a> {
    pub globally_enabled: bool,
    pub kill_switch: bool,
    pub workspace_id: &'a str,
    pub workspace_allowlist: &'a [String],
    pub route_id: &'a str,
    pub provider_id: &'a str,
    pub model_id: &'a str,
    pub route_allowlist: &'a [SemanticRouteAllowlistEntry],
    pub policy_id: Option<&'a str>,
    pub policy_revision: Option<u16>,
    pub fallback_route_index: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticFoldRuntimeDecision {
    pub configured_mode: SemanticFoldRuntimeMode,
    pub effective_mode: SemanticFoldRuntimeMode,
    pub fallback_reason: Option<SemanticFoldFallbackReason>,
    pub semantic_final_guard_required: bool,
    pub main_final_guard_required: bool,
}

pub fn resolve_semantic_fold_runtime(
    input: SemanticFoldRuntimeInput<'_>,
) -> SemanticFoldRuntimeDecision {
    let configured_mode = if input.globally_enabled {
        SemanticFoldRuntimeMode::Canary
    } else {
        SemanticFoldRuntimeMode::Disabled
    };
    let reason = if !input.globally_enabled || input.kill_switch {
        Some(SemanticFoldFallbackReason::Disabled)
    } else if !input
        .workspace_allowlist
        .iter()
        .any(|workspace| workspace == input.workspace_id)
    {
        Some(SemanticFoldFallbackReason::WorkspaceNotAllowlisted)
    } else if input.fallback_route_index.is_some() {
        Some(SemanticFoldFallbackReason::RouteNotAllowlisted)
    } else if input.policy_id.is_none_or(str::is_empty) || input.policy_revision.is_none() {
        Some(SemanticFoldFallbackReason::PolicyMissing)
    } else {
        let matching_route = input.route_allowlist.iter().find(|route| {
            route.route_id == input.route_id
                && route.provider_id == input.provider_id
                && route.model_id == input.model_id
        });
        match matching_route {
            None => Some(SemanticFoldFallbackReason::RouteNotAllowlisted),
            Some(route)
                if Some(route.data_processing_policy_id.as_str()) != input.policy_id
                    || Some(route.data_processing_policy_revision) != input.policy_revision
                    || route.data_processing_policy_revision != SEMANTIC_RENDER_SCHEMA_REVISION =>
            {
                Some(SemanticFoldFallbackReason::PolicyMismatch)
            }
            Some(_) => None,
        }
    };
    SemanticFoldRuntimeDecision {
        configured_mode,
        effective_mode: if reason.is_none() {
            SemanticFoldRuntimeMode::Canary
        } else {
            SemanticFoldRuntimeMode::Disabled
        },
        fallback_reason: reason,
        semantic_final_guard_required: true,
        main_final_guard_required: true,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticOutboundEvidence {
    schema_revision: u16,
    data_classes: Vec<SemanticDataClass>,
    policy_decision: SemanticPolicyDecision,
    policy_revision: u16,
    content_digest_sha256: String,
}

impl SemanticOutboundEvidence {
    pub fn from_preflight(
        input: &SemanticRenderInput,
        expected_classes: &[SemanticDataClass],
        policy_decision: SemanticPolicyDecision,
        policy_revision: u16,
    ) -> Result<Self, SemanticFoldContractError> {
        input.validate()?;
        let mut derived = Vec::new();
        if input.goal.is_some()
            || !input.constraints.is_empty()
            || !input.decisions.is_empty()
            || !input.completed_work.is_empty()
            || !input.remaining_work.is_empty()
            || !input.material_outcomes.is_empty()
            || !input.errors_and_risks.is_empty()
        {
            derived.push(SemanticDataClass::ShareableFact);
        }
        if !input.durable_references.is_empty() {
            derived.push(SemanticDataClass::DurableReference);
        }
        let mut expected = expected_classes.to_vec();
        expected.sort_unstable();
        expected.dedup();
        if expected != derived || policy_revision != SEMANTIC_RENDER_SCHEMA_REVISION {
            return Err(SemanticFoldContractError::InvalidEvidence);
        }
        let encoded =
            serde_json::to_vec(input).map_err(|_| SemanticFoldContractError::InvalidInput)?;
        let digest = Sha256::digest(
            [
                b"zen-agent/v0.19.2/semantic-render-input/v1\n".as_slice(),
                encoded.as_slice(),
            ]
            .concat(),
        );
        let evidence = Self {
            schema_revision: SEMANTIC_RENDER_SCHEMA_REVISION,
            data_classes: derived,
            policy_decision,
            policy_revision,
            content_digest_sha256: format!("{digest:x}"),
        };
        evidence.validate()?;
        Ok(evidence)
    }

    pub fn validate(&self) -> Result<(), SemanticFoldContractError> {
        if self.schema_revision != SEMANTIC_RENDER_SCHEMA_REVISION
            || self.policy_revision != SEMANTIC_RENDER_SCHEMA_REVISION
            || self.data_classes.is_empty()
            || self.data_classes.windows(2).any(|pair| pair[0] >= pair[1])
            || self.content_digest_sha256.len() != 64
            || !self
                .content_digest_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(SemanticFoldContractError::InvalidEvidence);
        }
        Ok(())
    }

    pub const fn policy_decision(&self) -> SemanticPolicyDecision {
        self.policy_decision
    }

    pub fn data_classes(&self) -> &[SemanticDataClass] {
        &self.data_classes
    }

    pub const fn policy_revision(&self) -> u16 {
        self.policy_revision
    }

    pub fn content_digest_sha256(&self) -> &str {
        &self.content_digest_sha256
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticFoldContractError {
    InvalidInput,
    InvalidOutput,
    InvalidEvidence,
    InvalidBreaker,
    InvalidRuntimeConfig,
    ArithmeticOverflow,
}

impl fmt::Display for SemanticFoldContractError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidInput => "invalid_semantic_input",
            Self::InvalidOutput => "invalid_semantic_output",
            Self::InvalidEvidence => "invalid_semantic_evidence",
            Self::InvalidBreaker => "invalid_semantic_breaker",
            Self::InvalidRuntimeConfig => "invalid_semantic_runtime_config",
            Self::ArithmeticOverflow => "semantic_arithmetic_overflow",
        })
    }
}

impl Error for SemanticFoldContractError {}
