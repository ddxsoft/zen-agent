use serde::{Deserialize, Serialize};

pub const LEGACY_DEFAULT_MAX_CONTEXT_UNITS: u32 = 8_000;
pub const LEGACY_WARN_CONTEXT_PERCENT: u8 = 70;
pub const LEGACY_CRITICAL_CONTEXT_PERCENT: u8 = 90;
pub const LEGACY_MEMORY_RECALL_LIMIT: usize = 12;
pub const LEGACY_MEMORY_RECALL_CHAR_BUDGET: usize = 4_096;
pub const LEGACY_MEMORY_RECALL_MIN_SCORE: i64 = 1;
pub const LEGACY_TOOL_RULE_PROMPT_CHAR_CAP: usize = 768;
pub const LEGACY_MEMORY_EVIDENCE_LIMIT: usize = 8;
pub const LEGACY_PROFILE_FACT_LIMIT: usize = 16;
pub const LEGACY_SKILL_BLOCK_LIMIT: usize = usize::MAX;
pub const DEFAULT_EMBEDDING_QUERY_MAX_CHARS: usize = 512;
pub const CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD: &str = "tool_projection_reload";
pub const CONTEXT_REDUCTION_STAGE_TOOL_LLM_SUMMARIZER: &str = "tool_llm_summarizer";
pub const CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT: &str = "transcript_llm_autocompact";
pub const CONTEXT_REDUCTION_DEGRADED_PROJECTION_MISSING: &str = "projection_missing";
pub const CONTEXT_REDUCTION_DEGRADED_PROJECTION_STALE: &str = "projection_stale";
pub const CONTEXT_REDUCTION_DEGRADED_LLM_VALIDATION_FAILED: &str = "llm_validation_failed";
pub const CONTEXT_REDUCTION_DEGRADED_LLM_BREAKER_OPEN: &str = "llm_breaker_open";
pub const CONTEXT_REDUCTION_DEGRADED_LLM_PROVIDER_TIMEOUT: &str = "llm_provider_timeout";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextBudgetDegradedReason {
    ProviderWindowMissingFallback,
}

impl ContextBudgetDegradedReason {
    pub const ALL: [Self; 1] = [Self::ProviderWindowMissingFallback];

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::ProviderWindowMissingFallback => "provider_window_missing_fallback",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextBudgetEnvelopeInput {
    pub provider_window_units: Option<u32>,
    pub policy_max_context_units: Option<u32>,
    pub requested_output_units: u32,
    pub min_output_reserve_units: u32,
    pub tool_schema_reserve_units: u32,
    pub protocol_overhead_units: u32,
    pub safety_margin_units: u32,
    pub missing_provider_safety_margin_units: u32,
    pub compaction_trigger_percent: u8,
    pub hard_limit_percent: u8,
    pub estimator_revision: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextBudgetEnvelope {
    pub provider_window_units: u32,
    pub effective_window_units: u32,
    pub requested_output_units: u32,
    pub output_reserve_units: u32,
    pub provider_input_capacity_units: u32,
    pub tool_schema_reserve_units: u32,
    pub protocol_overhead_units: u32,
    pub safety_margin_units: u32,
    pub hard_input_limit_units: u32,
    pub candidate_capacity_units: u32,
    pub soft_trigger_units: u32,
    pub estimator_revision: u16,
    pub degraded_reason: Option<ContextBudgetDegradedReason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextBudgetEnvelopeError {
    ProviderWindowIsZero,
    InvalidPercentOrder {
        compaction_trigger_percent: u8,
        hard_limit_percent: u8,
    },
    OutputReserveExceedsWindow {
        output_reserve_units: u32,
        effective_window_units: u32,
    },
    InsufficientInputCapacity,
    ArithmeticOverflow,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContextCandidateId(String);

impl ContextCandidateId {
    pub fn new(value: impl Into<String>) -> Result<Self, ContextCandidateIdError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(ContextCandidateIdError::Empty);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextCandidateIdError {
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ContextSourceKind {
    System,
    ToolSchema,
    Profile,
    Skill,
    Memory,
    Knowledge,
    SessionProjection,
    Replay,
    CurrentUser,
    ActiveToolChain,
}

impl ContextSourceKind {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::ToolSchema => "tool_schema",
            Self::Profile => "profile",
            Self::Skill => "skill",
            Self::Memory => "memory",
            Self::Knowledge => "knowledge",
            Self::SessionProjection => "session_projection",
            Self::Replay => "replay",
            Self::CurrentUser => "current_user",
            Self::ActiveToolChain => "active_tool_chain",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextTrimStrategy {
    RejectIfOversized,
    DropUnusedToolsThenReject,
    StructuredTrim,
    OldestFrameFirst,
    TailOrItemTrim,
    LowestValueFirst,
}

impl ContextTrimStrategy {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::RejectIfOversized => "reject_if_oversized",
            Self::DropUnusedToolsThenReject => "drop_unused_tools_then_reject",
            Self::StructuredTrim => "structured_trim",
            Self::OldestFrameFirst => "oldest_frame_first",
            Self::TailOrItemTrim => "tail_or_item_trim",
            Self::LowestValueFirst => "lowest_value_first",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextOrigin {
    pub source_item_id: Option<String>,
    pub source_sequence_start: Option<i64>,
    pub source_sequence_end: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextCandidate {
    pub id: ContextCandidateId,
    pub source: ContextSourceKind,
    pub content: String,
    pub estimated_units: u32,
    pub rendered_bytes: usize,
    pub priority: ContextSectionPriority,
    pub min_units: u32,
    pub max_units: Option<u32>,
    pub max_rendered_bytes: Option<usize>,
    pub required: bool,
    pub freshness: Option<i64>,
    pub relevance_millis: Option<u16>,
    pub origin: ContextOrigin,
    pub trim_strategy: ContextTrimStrategy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalBudgetPlanInput {
    pub envelope: ContextBudgetEnvelope,
    pub candidates: Vec<ContextCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptAssemblyPlan {
    pub selected: Vec<PlannedContextItem>,
    pub decisions: Vec<ContextCandidateDecision>,
    pub estimated_input_units: u32,
    pub remaining_units: u32,
    pub requires_reduction: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedContextItem {
    pub candidate_id: ContextCandidateId,
    pub source: ContextSourceKind,
    pub rendered_content: String,
    pub selected_units: u32,
    pub render_order: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextCandidateDecision {
    pub candidate_id: ContextCandidateId,
    pub kind: ContextDecisionKind,
    pub reason: ContextDecisionReason,
    pub before_units: u32,
    pub after_units: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextDecisionKind {
    Selected,
    Trimmed,
    Dropped,
    Protected,
    Rejected,
}

impl ContextDecisionKind {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::Selected => "selected",
            Self::Trimmed => "trimmed",
            Self::Dropped => "dropped",
            Self::Protected => "protected",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextDecisionReason {
    RequiredCandidate,
    ExplicitUnitCap,
    ExplicitByteCap,
    BudgetExhausted,
    LowerPriority,
    LowerRelevance,
    MinimumAllocationUnsatisfied,
    CriticalInputExceedsBudget,
    ProviderWindowMissingFallback,
}

impl ContextDecisionReason {
    pub const ALL: [Self; 9] = [
        Self::RequiredCandidate,
        Self::ExplicitUnitCap,
        Self::ExplicitByteCap,
        Self::BudgetExhausted,
        Self::LowerPriority,
        Self::LowerRelevance,
        Self::MinimumAllocationUnsatisfied,
        Self::CriticalInputExceedsBudget,
        Self::ProviderWindowMissingFallback,
    ];

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::RequiredCandidate => "required_candidate",
            Self::ExplicitUnitCap => "explicit_unit_cap",
            Self::ExplicitByteCap => "explicit_byte_cap",
            Self::BudgetExhausted => "budget_exhausted",
            Self::LowerPriority => "lower_priority",
            Self::LowerRelevance => "lower_relevance",
            Self::MinimumAllocationUnsatisfied => "minimum_allocation_unsatisfied",
            Self::CriticalInputExceedsBudget => "critical_input_exceeds_budget",
            Self::ProviderWindowMissingFallback => "provider_window_missing_fallback",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextPlanningError {
    InvalidRequiredCandidate {
        candidate_id: ContextCandidateId,
        reason: String,
    },
    DuplicateCandidateId {
        candidate_id: ContextCandidateId,
    },
    CriticalInputExceedsBudget {
        required_units: u32,
        candidate_capacity_units: u32,
    },
    UnsupportedEstimatorRevision {
        envelope_revision: u16,
        planner_revision: u16,
    },
    ArithmeticOverflow,
}

pub fn utilization_percent(used_units: u32, limit_units: u32) -> u8 {
    if limit_units == 0 {
        return 100;
    }
    let numerator = u64::from(used_units).saturating_mul(100);
    numerator.div_ceil(u64::from(limit_units)).min(100) as u8
}

pub fn resolve_context_budget_envelope(
    input: ContextBudgetEnvelopeInput,
) -> Result<ContextBudgetEnvelope, ContextBudgetEnvelopeError> {
    if !(input.compaction_trigger_percent < input.hard_limit_percent
        && input.hard_limit_percent <= 100)
    {
        return Err(ContextBudgetEnvelopeError::InvalidPercentOrder {
            compaction_trigger_percent: input.compaction_trigger_percent,
            hard_limit_percent: input.hard_limit_percent,
        });
    }

    let (provider_window_units, degraded_reason) = match input.provider_window_units {
        Some(0) => return Err(ContextBudgetEnvelopeError::ProviderWindowIsZero),
        Some(value) => (value, None),
        None => (
            LEGACY_DEFAULT_MAX_CONTEXT_UNITS,
            Some(ContextBudgetDegradedReason::ProviderWindowMissingFallback),
        ),
    };
    let policy_window_units = input
        .policy_max_context_units
        .unwrap_or(provider_window_units);
    let effective_window_units = provider_window_units.min(policy_window_units);
    let output_reserve_units = input
        .requested_output_units
        .max(input.min_output_reserve_units);
    if output_reserve_units > effective_window_units {
        return Err(ContextBudgetEnvelopeError::OutputReserveExceedsWindow {
            output_reserve_units,
            effective_window_units,
        });
    }

    let provider_input_capacity_units = effective_window_units
        .checked_sub(output_reserve_units)
        .ok_or(ContextBudgetEnvelopeError::ArithmeticOverflow)?;
    let safety_margin_units = if degraded_reason.is_some() {
        input.missing_provider_safety_margin_units
    } else {
        input.safety_margin_units
    };
    let hard_ceiling = u64::from(provider_input_capacity_units)
        .checked_mul(u64::from(input.hard_limit_percent))
        .ok_or(ContextBudgetEnvelopeError::ArithmeticOverflow)?
        / 100;
    let hard_ceiling =
        u32::try_from(hard_ceiling).map_err(|_| ContextBudgetEnvelopeError::ArithmeticOverflow)?;
    let hard_input_limit_units = hard_ceiling
        .checked_sub(safety_margin_units)
        .ok_or(ContextBudgetEnvelopeError::InsufficientInputCapacity)?;
    let candidate_capacity_units = hard_input_limit_units
        .checked_sub(input.protocol_overhead_units)
        .ok_or(ContextBudgetEnvelopeError::InsufficientInputCapacity)?;
    let soft_trigger_units = u32::try_from(
        u64::from(provider_input_capacity_units)
            .checked_mul(u64::from(input.compaction_trigger_percent))
            .ok_or(ContextBudgetEnvelopeError::ArithmeticOverflow)?
            / 100,
    )
    .map_err(|_| ContextBudgetEnvelopeError::ArithmeticOverflow)?;
    if soft_trigger_units >= hard_input_limit_units {
        return Err(ContextBudgetEnvelopeError::InsufficientInputCapacity);
    }

    Ok(ContextBudgetEnvelope {
        provider_window_units,
        effective_window_units,
        requested_output_units: input.requested_output_units,
        output_reserve_units,
        provider_input_capacity_units,
        tool_schema_reserve_units: input.tool_schema_reserve_units,
        protocol_overhead_units: input.protocol_overhead_units,
        safety_margin_units,
        hard_input_limit_units,
        candidate_capacity_units,
        soft_trigger_units,
        estimator_revision: input.estimator_revision,
        degraded_reason,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextBudgetPolicy {
    pub max_context_units: Option<u32>,
    pub warn_context_percent: u8,
    pub critical_context_percent: u8,
    pub memory_recall_limit: usize,
    pub memory_recall_char_budget: usize,
    pub memory_recall_min_score: i64,
    pub tool_rule_prompt_char_cap: usize,
    pub memory_evidence_limit: usize,
    pub profile_fact_limit: usize,
    pub skill_block_limit: usize,
    pub section_budgets: Vec<ContextSectionBudget>,
    pub provider_calibration_mode: ProviderCalibrationMode,
    pub hybrid_recall_enabled: bool,
    pub remote_embedding_enabled: bool,
    pub embedding_query_max_chars: usize,
    pub require_vector_triage_evidence: bool,
    pub working_memory_enabled: bool,
    pub working_memory_key_prefix: String,
    pub working_memory_limit: usize,
    pub working_memory_char_budget: usize,
    #[serde(default)]
    pub global_context_planner_shadow_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContextBudgetPolicyOverride {
    pub max_context_units: Option<u32>,
    pub warn_context_percent: Option<u8>,
    pub critical_context_percent: Option<u8>,
    pub memory_recall_limit: Option<usize>,
    pub memory_recall_char_budget: Option<usize>,
    pub memory_recall_min_score: Option<i64>,
    pub tool_rule_prompt_char_cap: Option<usize>,
    pub memory_evidence_limit: Option<usize>,
    pub profile_fact_limit: Option<usize>,
    pub skill_block_limit: Option<usize>,
    pub hybrid_recall_enabled: Option<bool>,
    pub remote_embedding_enabled: Option<bool>,
    pub embedding_query_max_chars: Option<usize>,
    pub require_vector_triage_evidence: Option<bool>,
    pub working_memory_enabled: Option<bool>,
    pub working_memory_key_prefix: Option<String>,
    pub working_memory_limit: Option<usize>,
    pub working_memory_char_budget: Option<usize>,
    #[serde(default)]
    pub global_context_planner_shadow_enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextReductionPolicy {
    pub orchestrator_enabled: bool,
    pub new_reduction_stages_enabled: bool,
    pub tool_result_budget_bytes: usize,
    pub deterministic_tool_rules_enabled: bool,
    pub prefer_markdown_tool_output: bool,
    pub microcompact_enabled: bool,
    pub microcompact_keep_recent: usize,
    pub deterministic_autocompact_enabled: bool,
    pub autocompact_keep_recent_messages: usize,
    pub tool_llm_summarizer_enabled: bool,
    pub tool_summarizer_threshold_tokens: usize,
    pub tool_summarizer_max_payload_tokens: usize,
    pub tool_summarizer_model: Option<String>,
    pub transcript_llm_autocompact_enabled: bool,
    pub transcript_summarizer_threshold_tokens: usize,
    pub transcript_summarizer_max_payload_tokens: usize,
    pub transcript_summarizer_model: Option<String>,
    pub compaction_trigger_percent: u8,
    pub hard_limit_percent: u8,
    pub max_consecutive_compaction_failures: u8,
    pub global_context_planner_enabled: bool,
    pub global_context_planner_shadow_enabled: bool,
    pub composable_reduction_pipeline_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextPlanningRuntimeMode {
    Legacy,
    Shadow,
    Planned,
}

impl ContextPlanningRuntimeMode {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Shadow => "shadow",
            Self::Planned => "planned",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextPlanningPolicyNormalizationReason {
    PipelineRequiresPlanner,
    PlannerRequiresPipeline,
}

impl ContextPlanningPolicyNormalizationReason {
    pub const ALL: [Self; 2] = [Self::PipelineRequiresPlanner, Self::PlannerRequiresPipeline];

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::PipelineRequiresPlanner => "pipeline_requires_planner",
            Self::PlannerRequiresPipeline => "planner_requires_pipeline",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContextPlanningRolloutOverride {
    pub planner_enabled: Option<bool>,
    pub shadow_enabled: Option<bool>,
    pub pipeline_enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContextReductionLlmCanaryOverride {
    pub tool_llm_summarizer_enabled: Option<bool>,
    pub transcript_llm_autocompact_enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContextReductionPolicyOverride {
    pub new_reduction_stages_enabled: Option<bool>,
    pub microcompact_enabled: Option<bool>,
    pub deterministic_autocompact_enabled: Option<bool>,
    pub compaction_trigger_percent: Option<u8>,
    pub hard_limit_percent: Option<u8>,
    pub max_consecutive_compaction_failures: Option<u8>,
    #[serde(default)]
    pub llm: Option<ContextReductionLlmCanaryOverride>,
    #[serde(default)]
    pub planning: Option<ContextPlanningRolloutOverride>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextReductionPolicyResolutionInput {
    pub release_default: ContextReductionPolicy,
    pub workspace_override: Option<ContextReductionPolicyOverride>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedContextReductionPolicy {
    pub policy: ContextReductionPolicy,
    pub policy_source: ContextPolicySource,
    pub canary_active: bool,
    pub context_planning_mode: ContextPlanningRuntimeMode,
    pub normalization_reason: Option<ContextPlanningPolicyNormalizationReason>,
}

impl Default for ContextReductionPolicy {
    fn default() -> Self {
        Self {
            orchestrator_enabled: true,
            new_reduction_stages_enabled: false,
            tool_result_budget_bytes: 0,
            deterministic_tool_rules_enabled: false,
            prefer_markdown_tool_output: false,
            microcompact_enabled: false,
            microcompact_keep_recent: 0,
            deterministic_autocompact_enabled: false,
            autocompact_keep_recent_messages: 0,
            tool_llm_summarizer_enabled: false,
            tool_summarizer_threshold_tokens: 0,
            tool_summarizer_max_payload_tokens: 0,
            tool_summarizer_model: None,
            transcript_llm_autocompact_enabled: false,
            transcript_summarizer_threshold_tokens: 0,
            transcript_summarizer_max_payload_tokens: 0,
            transcript_summarizer_model: None,
            compaction_trigger_percent: LEGACY_WARN_CONTEXT_PERCENT,
            hard_limit_percent: LEGACY_CRITICAL_CONTEXT_PERCENT,
            max_consecutive_compaction_failures: 3,
            global_context_planner_enabled: true,
            global_context_planner_shadow_enabled: false,
            composable_reduction_pipeline_enabled: true,
        }
    }
}

impl ContextReductionPolicy {
    pub fn resolve(input: ContextReductionPolicyResolutionInput) -> ResolvedContextReductionPolicy {
        let release_default_was_planned = input.release_default.global_context_planner_enabled
            && input.release_default.composable_reduction_pipeline_enabled;
        let mut policy = input.release_default;
        let mut policy_source = ContextPolicySource::ReleaseDefault;

        if let Some(override_policy) = input.workspace_override {
            policy_source = ContextPolicySource::WorkspaceOverride;
            if let Some(value) = override_policy.new_reduction_stages_enabled {
                policy.new_reduction_stages_enabled = value;
            }
            if let Some(value) = override_policy.microcompact_enabled {
                policy.microcompact_enabled = value;
            }
            if let Some(value) = override_policy.deterministic_autocompact_enabled {
                policy.deterministic_autocompact_enabled = value;
            }
            if let Some(value) = override_policy.compaction_trigger_percent {
                policy.compaction_trigger_percent = value;
            }
            if let Some(value) = override_policy.hard_limit_percent {
                policy.hard_limit_percent = value;
            }
            if let Some(value) = override_policy.max_consecutive_compaction_failures {
                policy.max_consecutive_compaction_failures = value;
            }
            if let Some(llm) = override_policy.llm {
                if let Some(value) = llm.tool_llm_summarizer_enabled {
                    policy.tool_llm_summarizer_enabled = value;
                }
                if let Some(value) = llm.transcript_llm_autocompact_enabled {
                    policy.transcript_llm_autocompact_enabled = value;
                }
            }
            if let Some(planning) = override_policy.planning {
                if let Some(value) = planning.planner_enabled {
                    policy.global_context_planner_enabled = value;
                }
                if let Some(value) = planning.shadow_enabled {
                    policy.global_context_planner_shadow_enabled = value;
                }
                if let Some(value) = planning.pipeline_enabled {
                    policy.composable_reduction_pipeline_enabled = value;
                }
            }
        }

        let normalization_reason = match (
            policy.global_context_planner_enabled,
            policy.composable_reduction_pipeline_enabled,
        ) {
            (false, true) => {
                policy.composable_reduction_pipeline_enabled = false;
                Some(ContextPlanningPolicyNormalizationReason::PipelineRequiresPlanner)
            }
            (true, false) => {
                policy.global_context_planner_enabled = false;
                Some(ContextPlanningPolicyNormalizationReason::PlannerRequiresPipeline)
            }
            _ => None,
        };
        let context_planning_mode = if policy.global_context_planner_enabled {
            ContextPlanningRuntimeMode::Planned
        } else if policy.global_context_planner_shadow_enabled {
            ContextPlanningRuntimeMode::Shadow
        } else {
            ContextPlanningRuntimeMode::Legacy
        };
        let canary_active = !release_default_was_planned
            && policy_source == ContextPolicySource::WorkspaceOverride
            && context_planning_mode == ContextPlanningRuntimeMode::Planned;

        ResolvedContextReductionPolicy {
            policy,
            policy_source,
            canary_active,
            context_planning_mode,
            normalization_reason,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReductionStageId {
    ToolProjectionReload,
    Microcompact,
    DeterministicAutocompact,
    TranscriptLlmAutocompact,
}

impl ReductionStageId {
    pub const ALL: [Self; 4] = [
        Self::ToolProjectionReload,
        Self::Microcompact,
        Self::DeterministicAutocompact,
        Self::TranscriptLlmAutocompact,
    ];

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::ToolProjectionReload => "tool_projection_reload",
            Self::Microcompact => "microcompact",
            Self::DeterministicAutocompact => "deterministic_autocompact",
            Self::TranscriptLlmAutocompact => "transcript_llm_autocompact",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReductionSkipReason {
    BelowSoftTrigger,
    DisabledByPolicy,
    ReplayRangeCovered,
    NoEligibleInput,
    BreakerOpen,
}

impl ReductionSkipReason {
    pub const ALL: [Self; 5] = [
        Self::BelowSoftTrigger,
        Self::DisabledByPolicy,
        Self::ReplayRangeCovered,
        Self::NoEligibleInput,
        Self::BreakerOpen,
    ];

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::BelowSoftTrigger => "below_soft_trigger",
            Self::DisabledByPolicy => "disabled_by_policy",
            Self::ReplayRangeCovered => "replay_range_covered",
            Self::NoEligibleInput => "no_eligible_input",
            Self::BreakerOpen => "breaker_open",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReductionDegradedReason {
    StageFailedContinue,
    ProvisionalRequestView,
    RemeasureFailed,
}

impl ReductionDegradedReason {
    pub const ALL: [Self; 3] = [
        Self::StageFailedContinue,
        Self::ProvisionalRequestView,
        Self::RemeasureFailed,
    ];

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::StageFailedContinue => "stage_failed_continue",
            Self::ProvisionalRequestView => "provisional_request_view",
            Self::RemeasureFailed => "remeasure_failed",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FinalGuardState {
    Safe,
    ContinueReduction,
    ContextExhausted,
}

impl FinalGuardState {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::ContinueReduction => "continue_reduction",
            Self::ContextExhausted => "context_exhausted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FinalGuardReason {
    WithinHardLimit,
    ReductionStillAvailable,
    FinalHardLimitExceeded,
    EnvelopeInvalid,
    PipelineIncompleteAtProviderBoundary,
}

impl FinalGuardReason {
    pub const ALL: [Self; 5] = [
        Self::WithinHardLimit,
        Self::ReductionStillAvailable,
        Self::FinalHardLimitExceeded,
        Self::EnvelopeInvalid,
        Self::PipelineIncompleteAtProviderBoundary,
    ];

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::WithinHardLimit => "within_hard_limit",
            Self::ReductionStillAvailable => "reduction_still_available",
            Self::FinalHardLimitExceeded => "final_hard_limit_exceeded",
            Self::EnvelopeInvalid => "envelope_invalid",
            Self::PipelineIncompleteAtProviderBoundary => {
                "pipeline_incomplete_at_provider_boundary"
            }
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReductionInvocation {
    SubmitPrompt,
    ToolLoopRecheck,
}

impl ReductionInvocation {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::SubmitPrompt => "submit_prompt",
            Self::ToolLoopRecheck => "tool_loop_recheck",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReductionOutcome {
    NoOp,
    LegacyDeterministicPreserved,
    ToolResultBudgetApplied {
        truncated_count: u32,
        bytes_freed: u32,
    },
    ToolResultRulesApplied {
        projection_id: String,
        bytes_freed: u32,
    },
    ToolResultHardTruncated {
        projection_id: String,
        reason: String,
    },
    MicrocompactProjectionUpdated {
        envelopes_cleared: u32,
        checkpoint_id: Option<String>,
    },
    DeterministicCompactionApplied {
        checkpoint_id: String,
    },
    LlmCompactionAttempted {
        attempt_state: String,
    },
    SummarizationFailed {
        reason: String,
        consecutive_failures: u8,
    },
    ContextExhausted {
        utilization_pct: u8,
        reason: String,
    },
}

impl ReductionOutcome {
    pub fn canonical_name(&self) -> &'static str {
        match self {
            Self::NoOp => "noop",
            Self::LegacyDeterministicPreserved => "legacy_deterministic_preserved",
            Self::ToolResultBudgetApplied { .. } => "tool_result_budget_applied",
            Self::ToolResultRulesApplied { .. } => "tool_result_rules_applied",
            Self::ToolResultHardTruncated { .. } => "tool_result_hard_truncated",
            Self::MicrocompactProjectionUpdated { .. } => "microcompact_projection_updated",
            Self::DeterministicCompactionApplied { .. } => "deterministic_compaction_applied",
            Self::LlmCompactionAttempted { .. } => "llm_compaction_attempted",
            Self::SummarizationFailed { .. } => "summarization_failed",
            Self::ContextExhausted { .. } => "context_exhausted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContextReductionStats {
    pub invocation_count: u64,
    pub noop_count: u64,
    pub bytes_freed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReductionApplyMode {
    InPlaceMutate,
    ProjectionReload,
    NoApply,
}

impl ReductionApplyMode {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::InPlaceMutate => "in_place_mutate",
            Self::ProjectionReload => "projection_reload",
            Self::NoApply => "no_apply",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReductionInvocationKind {
    SubmitPrompt,
    ToolLoopRecheck,
}

impl ReductionInvocationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SubmitPrompt => "submit_prompt",
            Self::ToolLoopRecheck => "tool_loop_recheck",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReductionMetricsWindow {
    pub start_unix_secs: i64,
    pub end_unix_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReductionMetricsComparabilityKey {
    pub workspace_id: String,
    pub policy_digest: String,
    pub policy_source: ContextPolicySource,
    pub provider: String,
    pub model: String,
    pub effective_max_context_units: u32,
    pub invocation_kind: ReductionInvocationKind,
    pub sample_schema_revision: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReductionInvocationMetricSample {
    pub sample_id: String,
    pub task_id: Option<String>,
    pub session_id: String,
    pub comparability_key: ReductionMetricsComparabilityKey,
    pub effective_units_before: u32,
    pub effective_units_after: u32,
    pub reduction_apply_mode: ReductionApplyMode,
    pub reduction_outcome: String,
    pub reduction_stage: String,
    pub context_exhausted: bool,
    pub compaction_disabled: bool,
    pub replay_baseline_skipped: bool,
    pub degraded_reason: Option<String>,
    pub recorded_at_unix_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReductionMetricsRollup {
    pub window: ReductionMetricsWindow,
    pub comparability_key: ReductionMetricsComparabilityKey,
    pub eligible_invocation_count: u64,
    pub apply_success_count: u64,
    pub noop_count: u64,
    pub context_exhausted_count: u64,
    pub compaction_disabled_count: u64,
    pub replay_baseline_skip_count: u64,
    pub degraded_reason_nonzero_count: u64,
    pub llm_attempt_count: u64,
    pub llm_breaker_open_count: u64,
    pub llm_validation_failure_count: u64,
    pub llm_provider_timeout_count: u64,
    pub effective_units_ratio_p95_x100: Option<u32>,
    pub insufficient_data: bool,
    pub insufficient_data_reason: Option<String>,
}

impl ReductionMetricsRollup {
    pub fn from_samples(
        window: ReductionMetricsWindow,
        key: ReductionMetricsComparabilityKey,
        samples: &[ReductionInvocationMetricSample],
    ) -> Self {
        let matching = samples
            .iter()
            .filter(|sample| sample.comparability_key == key)
            .collect::<Vec<_>>();
        let eligible_invocation_count = matching.len() as u64;
        let mut ratios = matching
            .iter()
            .filter_map(|sample| {
                (key.effective_max_context_units > 0).then_some(
                    sample.effective_units_after.saturating_mul(100)
                        / key.effective_max_context_units,
                )
            })
            .collect::<Vec<_>>();
        ratios.sort_unstable();
        let effective_units_ratio_p95_x100 = if ratios.is_empty() {
            None
        } else {
            let p95_index = ((ratios.len() * 95).div_ceil(100)).saturating_sub(1);
            ratios.get(p95_index.min(ratios.len() - 1)).copied()
        };
        let insufficient_data = eligible_invocation_count < 50;

        Self {
            window,
            comparability_key: key,
            eligible_invocation_count,
            apply_success_count: matching
                .iter()
                .filter(|sample| {
                    sample.reduction_apply_mode == ReductionApplyMode::InPlaceMutate
                        && sample.effective_units_after < sample.effective_units_before
                })
                .count() as u64,
            noop_count: matching
                .iter()
                .filter(|sample| sample.reduction_apply_mode != ReductionApplyMode::InPlaceMutate)
                .count() as u64,
            context_exhausted_count: matching
                .iter()
                .filter(|sample| sample.context_exhausted)
                .count() as u64,
            compaction_disabled_count: matching
                .iter()
                .filter(|sample| sample.compaction_disabled)
                .count() as u64,
            replay_baseline_skip_count: matching
                .iter()
                .filter(|sample| sample.replay_baseline_skipped)
                .count() as u64,
            degraded_reason_nonzero_count: matching
                .iter()
                .filter(|sample| sample.degraded_reason.is_some())
                .count() as u64,
            llm_attempt_count: matching
                .iter()
                .filter(|sample| is_llm_reduction_stage(&sample.reduction_stage))
                .count() as u64,
            llm_breaker_open_count: matching
                .iter()
                .filter(|sample| {
                    sample.degraded_reason.as_deref()
                        == Some(CONTEXT_REDUCTION_DEGRADED_LLM_BREAKER_OPEN)
                })
                .count() as u64,
            llm_validation_failure_count: matching
                .iter()
                .filter(|sample| {
                    sample.degraded_reason.as_deref()
                        == Some(CONTEXT_REDUCTION_DEGRADED_LLM_VALIDATION_FAILED)
                })
                .count() as u64,
            llm_provider_timeout_count: matching
                .iter()
                .filter(|sample| {
                    sample.degraded_reason.as_deref()
                        == Some(CONTEXT_REDUCTION_DEGRADED_LLM_PROVIDER_TIMEOUT)
                })
                .count() as u64,
            effective_units_ratio_p95_x100,
            insufficient_data,
            insufficient_data_reason: insufficient_data
                .then(|| "eligible_count_below_50".to_owned()),
        }
    }
}

fn is_llm_reduction_stage(stage: &str) -> bool {
    matches!(
        stage,
        CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT
            | CONTEXT_REDUCTION_STAGE_TOOL_LLM_SUMMARIZER
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanarySloVerdict {
    InsufficientData,
    Pass,
    Fail,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanaryPromotionAssessmentIntent {
    Assess,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanaryPromotionAssessmentInput {
    pub workspace_id: String,
    pub baseline_key: ReductionMetricsComparabilityKey,
    pub canary_key: ReductionMetricsComparabilityKey,
    pub baseline_window: ReductionMetricsWindow,
    pub canary_window: ReductionMetricsWindow,
    pub rollback_owner: String,
    pub operator_note: Option<String>,
    pub intent: CanaryPromotionAssessmentIntent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanaryPromotionRecord {
    pub record_id: String,
    pub workspace_id: String,
    pub baseline_policy_digest: String,
    pub canary_policy_digest: String,
    pub baseline_policy_source: ContextPolicySource,
    pub canary_policy_source: ContextPolicySource,
    pub provider: String,
    pub model: String,
    pub effective_max_context_units: u32,
    pub invocation_kind: ReductionInvocationKind,
    pub sample_schema_revision: u32,
    pub baseline_window: ReductionMetricsWindow,
    pub canary_window: ReductionMetricsWindow,
    pub baseline_eligible_invocation_count: u64,
    pub canary_eligible_invocation_count: u64,
    pub baseline_context_exhausted_rate_bps: u32,
    pub canary_context_exhausted_rate_bps: u32,
    pub baseline_compaction_disabled_rate_bps: u32,
    pub canary_compaction_disabled_rate_bps: u32,
    pub baseline_replay_baseline_skip_rate_bps: u32,
    pub canary_replay_baseline_skip_rate_bps: u32,
    pub baseline_llm_attempt_count: u64,
    pub canary_llm_attempt_count: u64,
    pub baseline_llm_breaker_open_count: u64,
    pub canary_llm_breaker_open_count: u64,
    pub baseline_llm_validation_failure_count: u64,
    pub canary_llm_validation_failure_count: u64,
    pub baseline_llm_provider_timeout_count: u64,
    pub canary_llm_provider_timeout_count: u64,
    pub baseline_pressure_p95_x100: Option<u32>,
    pub canary_pressure_p95_x100: Option<u32>,
    pub pressure_improvement_x100: Option<i32>,
    pub degraded_reason_nonzero: bool,
    pub slo_verdict: CanarySloVerdict,
    pub insufficient_data_reason: Option<String>,
    pub rollback_owner: String,
    pub operator_note: Option<String>,
    pub recorded_at_unix_secs: i64,
}

impl CanaryPromotionRecord {
    pub fn assess(
        record_id: String,
        baseline: ReductionMetricsRollup,
        canary: ReductionMetricsRollup,
        rollback_owner: String,
        operator_note: Option<String>,
        intent: CanaryPromotionAssessmentIntent,
        recorded_at_unix_secs: i64,
    ) -> Self {
        let baseline_key = baseline.comparability_key.clone();
        let canary_key = canary.comparability_key.clone();
        let baseline_context_exhausted_rate_bps = rate_bps(
            baseline.context_exhausted_count,
            baseline.eligible_invocation_count,
        );
        let canary_context_exhausted_rate_bps = rate_bps(
            canary.context_exhausted_count,
            canary.eligible_invocation_count,
        );
        let baseline_compaction_disabled_rate_bps = rate_bps(
            baseline.compaction_disabled_count,
            baseline.eligible_invocation_count,
        );
        let canary_compaction_disabled_rate_bps = rate_bps(
            canary.compaction_disabled_count,
            canary.eligible_invocation_count,
        );
        let baseline_replay_baseline_skip_rate_bps = rate_bps(
            baseline.replay_baseline_skip_count,
            baseline.eligible_invocation_count,
        );
        let canary_replay_baseline_skip_rate_bps = rate_bps(
            canary.replay_baseline_skip_count,
            canary.eligible_invocation_count,
        );
        let baseline_pressure_p95_x100 = baseline.effective_units_ratio_p95_x100;
        let canary_pressure_p95_x100 = canary.effective_units_ratio_p95_x100;
        let pressure_improvement_x100 = baseline_pressure_p95_x100
            .zip(canary_pressure_p95_x100)
            .map(|(baseline, canary)| baseline as i32 - canary as i32);
        let canary_llm_slo_failure = canary.llm_breaker_open_count > 0
            || canary.llm_validation_failure_count > 0
            || canary.llm_provider_timeout_count > 0;
        let degraded_reason_nonzero =
            canary.degraded_reason_nonzero_count > 0 || canary_llm_slo_failure;
        let insufficient_data_reason =
            canary_promotion_insufficient_data_reason(&baseline, &canary);
        let slo_verdict = match intent {
            CanaryPromotionAssessmentIntent::Stopped => CanarySloVerdict::Stopped,
            CanaryPromotionAssessmentIntent::Assess => {
                if insufficient_data_reason.is_some() {
                    CanarySloVerdict::InsufficientData
                } else if degraded_reason_nonzero
                    || pressure_improvement_x100.unwrap_or_default() < 5
                    || canary_context_exhausted_regressed(
                        baseline_context_exhausted_rate_bps,
                        canary_context_exhausted_rate_bps,
                        pressure_improvement_x100,
                    )
                    || rate_regressed_by_percent(
                        baseline_compaction_disabled_rate_bps,
                        canary_compaction_disabled_rate_bps,
                        10,
                    )
                    || replay_baseline_skip_rate_dropped_materially(
                        baseline_replay_baseline_skip_rate_bps,
                        canary_replay_baseline_skip_rate_bps,
                    )
                {
                    CanarySloVerdict::Fail
                } else {
                    CanarySloVerdict::Pass
                }
            }
        };

        Self {
            record_id,
            workspace_id: baseline_key.workspace_id.clone(),
            baseline_policy_digest: baseline_key.policy_digest,
            canary_policy_digest: canary_key.policy_digest,
            baseline_policy_source: baseline_key.policy_source,
            canary_policy_source: canary_key.policy_source,
            provider: baseline_key.provider,
            model: baseline_key.model,
            effective_max_context_units: baseline_key.effective_max_context_units,
            invocation_kind: baseline_key.invocation_kind,
            sample_schema_revision: baseline_key.sample_schema_revision,
            baseline_window: baseline.window,
            canary_window: canary.window,
            baseline_eligible_invocation_count: baseline.eligible_invocation_count,
            canary_eligible_invocation_count: canary.eligible_invocation_count,
            baseline_context_exhausted_rate_bps,
            canary_context_exhausted_rate_bps,
            baseline_compaction_disabled_rate_bps,
            canary_compaction_disabled_rate_bps,
            baseline_replay_baseline_skip_rate_bps,
            canary_replay_baseline_skip_rate_bps,
            baseline_llm_attempt_count: baseline.llm_attempt_count,
            canary_llm_attempt_count: canary.llm_attempt_count,
            baseline_llm_breaker_open_count: baseline.llm_breaker_open_count,
            canary_llm_breaker_open_count: canary.llm_breaker_open_count,
            baseline_llm_validation_failure_count: baseline.llm_validation_failure_count,
            canary_llm_validation_failure_count: canary.llm_validation_failure_count,
            baseline_llm_provider_timeout_count: baseline.llm_provider_timeout_count,
            canary_llm_provider_timeout_count: canary.llm_provider_timeout_count,
            baseline_pressure_p95_x100,
            canary_pressure_p95_x100,
            pressure_improvement_x100,
            degraded_reason_nonzero,
            slo_verdict,
            insufficient_data_reason,
            rollback_owner: sanitize_metadata(rollback_owner, 256).unwrap_or_default(),
            operator_note: operator_note.and_then(|note| sanitize_metadata(note, 1_024)),
            recorded_at_unix_secs,
        }
    }
}

fn canary_promotion_insufficient_data_reason(
    baseline: &ReductionMetricsRollup,
    canary: &ReductionMetricsRollup,
) -> Option<String> {
    let baseline_key = &baseline.comparability_key;
    let canary_key = &canary.comparability_key;
    if baseline.insufficient_data {
        return Some(
            baseline
                .insufficient_data_reason
                .clone()
                .unwrap_or_else(|| "baseline_rollup_insufficient_data".to_owned()),
        );
    }
    if canary.insufficient_data {
        return Some(
            canary
                .insufficient_data_reason
                .clone()
                .unwrap_or_else(|| "canary_rollup_insufficient_data".to_owned()),
        );
    }
    if baseline.eligible_invocation_count < 50 || canary.eligible_invocation_count < 50 {
        return Some("eligible_count_below_50".to_owned());
    }
    if baseline.effective_units_ratio_p95_x100.is_none()
        || canary.effective_units_ratio_p95_x100.is_none()
    {
        return Some("missing_pressure_p95".to_owned());
    }
    if baseline_key.workspace_id != canary_key.workspace_id {
        return Some("workspace_id_mismatch".to_owned());
    }
    if baseline_key.provider != canary_key.provider {
        return Some("provider_mismatch".to_owned());
    }
    if baseline_key.model != canary_key.model {
        return Some("model_mismatch".to_owned());
    }
    if baseline_key.effective_max_context_units != canary_key.effective_max_context_units {
        return Some("effective_max_context_units_mismatch".to_owned());
    }
    if baseline_key.invocation_kind != canary_key.invocation_kind {
        return Some("invocation_kind_mismatch".to_owned());
    }
    if baseline_key.sample_schema_revision != canary_key.sample_schema_revision {
        return Some("sample_schema_revision_mismatch".to_owned());
    }
    if baseline_key.workspace_id.trim().is_empty()
        || baseline_key.provider.trim().is_empty()
        || baseline_key.model.trim().is_empty()
        || baseline_key.effective_max_context_units == 0
    {
        return Some("missing_comparable_fields".to_owned());
    }
    if baseline.window.start_unix_secs >= baseline.window.end_unix_secs
        || canary.window.start_unix_secs >= canary.window.end_unix_secs
    {
        return Some("incomparable_windows".to_owned());
    }
    None
}

fn rate_bps(count: u64, total: u64) -> u32 {
    if total == 0 {
        return 0;
    }
    let bps = (count as u128).saturating_mul(10_000) / total as u128;
    bps.min(u32::MAX as u128) as u32
}

fn rate_regressed_by_percent(baseline_bps: u32, canary_bps: u32, percent: u32) -> bool {
    (canary_bps as u128).saturating_mul(100)
        > (baseline_bps as u128).saturating_mul(100 + percent as u128)
}

fn canary_context_exhausted_regressed(
    baseline_bps: u32,
    canary_bps: u32,
    pressure_improvement_x100: Option<i32>,
) -> bool {
    pressure_improvement_x100.unwrap_or_default() < 5
        && rate_regressed_by_percent(baseline_bps, canary_bps, 20)
}

fn replay_baseline_skip_rate_dropped_materially(baseline_bps: u32, canary_bps: u32) -> bool {
    baseline_bps > 0 && (canary_bps as u128).saturating_mul(100) < baseline_bps as u128 * 90
}

fn sanitize_metadata(value: String, max_len: usize) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let sanitized = trimmed
        .split_whitespace()
        .map(redact_sensitive_metadata_token)
        .collect::<Vec<_>>()
        .join(" ");
    Some(sanitized.chars().take(max_len).collect())
}

fn redact_sensitive_metadata_token(token: &str) -> String {
    let normalized = token.to_ascii_lowercase();
    if normalized.starts_with("sk-")
        || normalized.contains("=sk-")
        || normalized.contains("secret")
        || normalized.contains("token")
        || normalized.contains("credential")
        || normalized.contains("raw")
        || normalized.contains("prompt")
        || normalized.contains("transcript")
        || normalized.contains("provider")
        || normalized.contains("payload")
        || normalized.contains("summarizer")
    {
        "[REDACTED]".to_owned()
    } else {
        token.to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReductionApplyTarget {
    ToolCallId(String),
    MessageIndexRange { start: usize, end: usize },
    SourceSequenceRange { start: i64, end: i64 },
}

impl ReductionApplyTarget {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::ToolCallId(_) => "tool_call_id",
            Self::MessageIndexRange { .. } => "message_index_range",
            Self::SourceSequenceRange { .. } => "source_sequence_range",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReductionApplyMetadata {
    pub effective_units_before: u32,
    pub effective_units_after: u32,
    pub apply_mode: ReductionApplyMode,
    pub applied_source_range: Option<(i64, i64)>,
    pub apply_target: Option<ReductionApplyTarget>,
    pub degraded_reason: Option<String>,
}

impl ReductionApplyMetadata {
    pub fn no_apply(effective_units: u32) -> Self {
        Self {
            effective_units_before: effective_units,
            effective_units_after: effective_units,
            apply_mode: ReductionApplyMode::NoApply,
            applied_source_range: None,
            apply_target: None,
            degraded_reason: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextGuardState {
    pub session_id: crate::SessionId,
    pub compaction_disabled: bool,
    pub consecutive_compaction_failures: u8,
    pub last_utilization_pct: Option<u8>,
    pub last_failure_reason: Option<String>,
    pub updated_at: time::OffsetDateTime,
}

impl ContextGuardState {
    pub fn new(session_id: crate::SessionId, now: time::OffsetDateTime) -> Self {
        Self {
            session_id,
            compaction_disabled: false,
            consecutive_compaction_failures: 0,
            last_utilization_pct: None,
            last_failure_reason: None,
            updated_at: now,
        }
    }

    pub fn record_observation(mut self, utilization_pct: u8, now: time::OffsetDateTime) -> Self {
        self.last_utilization_pct = Some(utilization_pct);
        self.updated_at = now;
        self
    }

    pub fn record_compaction_success(
        mut self,
        utilization_pct: u8,
        now: time::OffsetDateTime,
    ) -> Self {
        self.compaction_disabled = false;
        self.consecutive_compaction_failures = 0;
        self.last_failure_reason = None;
        self.last_utilization_pct = Some(utilization_pct);
        self.updated_at = now;
        self
    }

    pub fn record_compaction_failure(
        mut self,
        policy: &ContextReductionPolicy,
        utilization_pct: u8,
        reason: impl Into<String>,
        now: time::OffsetDateTime,
    ) -> Self {
        self.consecutive_compaction_failures =
            self.consecutive_compaction_failures.saturating_add(1);
        self.compaction_disabled =
            self.consecutive_compaction_failures >= policy.max_consecutive_compaction_failures;
        self.last_utilization_pct = Some(utilization_pct);
        self.last_failure_reason = Some(reason.into());
        self.updated_at = now;
        self
    }

    pub fn should_abort_for_context_exhausted(
        &self,
        policy: &ContextReductionPolicy,
        utilization_pct: u8,
    ) -> bool {
        self.compaction_disabled && utilization_pct >= policy.hard_limit_percent
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSectionBudget {
    pub kind: String,
    pub priority: ContextSectionPriority,
    pub max_rendered_bytes: Option<usize>,
    pub max_context_units: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextSectionPriority {
    Critical,
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderCalibrationMode {
    Disabled,
    #[default]
    DiagnosticsOnly,
    Calibrated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextPolicySource {
    WorkspaceOverride,
    ProviderMetadata,
    ReleaseDefault,
    Degraded,
}

impl ContextPolicySource {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::WorkspaceOverride => "workspace_override",
            Self::ProviderMetadata => "provider_metadata",
            Self::ReleaseDefault => "release_default",
            Self::Degraded => "degraded",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPolicyResolutionInput {
    pub workspace_override: Option<ContextBudgetPolicyOverride>,
    pub provider_max_context_units: Option<u32>,
    pub unsafe_allow_exceed_provider_window: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedContextBudgetPolicy {
    pub policy: ContextBudgetPolicy,
    pub policy_source: ContextPolicySource,
    pub provider_window_clamped: bool,
    pub unsafe_provider_window_override: bool,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextAssemblyPlan {
    pub provider_max_context_units: Option<u32>,
    pub effective_max_context_units: u32,
    pub pressure_source: ContextPressureSource,
    pub estimated_used_units: u32,
    pub sections: Vec<ContextSectionPlan>,
    pub dropped_sections: Vec<ContextDropReason>,
    pub degraded_reason: Option<String>,
    pub policy_source: ContextPolicySource,
    pub provider_window_clamped: bool,
    pub unsafe_provider_window_override: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSectionPlan {
    pub kind: String,
    pub evidence_class: String,
    pub priority: ContextSectionPriority,
    pub budget_source: ContextSectionBudgetSource,
    pub budget_rendered_bytes: Option<usize>,
    pub rendered_bytes: usize,
    pub state: ContextSectionPlanState,
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextPressureSource {
    ProviderMetadataEstimate,
    ProviderUsageCalibrated,
    HeuristicEstimate,
    MissingProviderMaxContextUnits,
}

impl ContextPressureSource {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::ProviderMetadataEstimate => "provider_metadata_estimate",
            Self::ProviderUsageCalibrated => "provider_usage_calibrated",
            Self::HeuristicEstimate => "heuristic_estimate",
            Self::MissingProviderMaxContextUnits => "missing_provider_max_context_units",
        }
    }

    pub fn legacy_alias(self) -> Option<&'static str> {
        match self {
            Self::ProviderMetadataEstimate => Some("estimate_provider_metadata"),
            Self::HeuristicEstimate => Some("heuristic"),
            Self::ProviderUsageCalibrated | Self::MissingProviderMaxContextUnits => None,
        }
    }

    pub fn from_diagnostic_name(value: &str) -> Option<Self> {
        match value {
            "provider_metadata_estimate" | "estimate_provider_metadata" => {
                Some(Self::ProviderMetadataEstimate)
            }
            "provider_usage_calibrated" => Some(Self::ProviderUsageCalibrated),
            "heuristic_estimate" | "heuristic" => Some(Self::HeuristicEstimate),
            "missing_provider_max_context_units" => Some(Self::MissingProviderMaxContextUnits),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextSectionBudgetSource {
    CriticalUncapped,
    FlatPolicy,
    SectionBudget,
    ReleaseDefault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextSectionPlanState {
    Selected,
    Truncated,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextDropReason {
    pub section_kind: String,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderUsageEstimateEvidence {
    pub provider_id: String,
    pub model_id: String,
    pub estimator_revision: u16,
    pub invocation_id: String,
    pub estimated_input_units: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderUsageActualEvidence {
    pub provider_id: String,
    pub model_id: String,
    pub invocation_id: String,
    pub actual_input_tokens: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderUsageCalibrationInvalidReason {
    InvocationMismatch,
    ProviderMismatch,
    ModelMismatch,
    ZeroEstimate,
    ZeroActualUsage,
    ArithmeticOverflow,
}

impl ProviderUsageCalibrationInvalidReason {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::InvocationMismatch => "invocation_mismatch",
            Self::ProviderMismatch => "provider_mismatch",
            Self::ModelMismatch => "model_mismatch",
            Self::ZeroEstimate => "zero_estimate",
            Self::ZeroActualUsage => "zero_actual_usage",
            Self::ArithmeticOverflow => "arithmetic_overflow",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderUsageCalibrationRecord {
    pub provider_id: String,
    pub model_id: String,
    pub estimator_revision: u16,
    pub invocation_id: String,
    pub estimated_input_units: u32,
    pub actual_input_tokens: u32,
    pub observed_ratio_millis: u32,
}

impl ProviderUsageCalibrationRecord {
    pub fn pair(
        estimate: &ProviderUsageEstimateEvidence,
        actual: &ProviderUsageActualEvidence,
    ) -> Result<Self, ProviderUsageCalibrationInvalidReason> {
        if estimate.invocation_id != actual.invocation_id {
            return Err(ProviderUsageCalibrationInvalidReason::InvocationMismatch);
        }
        if estimate.provider_id != actual.provider_id {
            return Err(ProviderUsageCalibrationInvalidReason::ProviderMismatch);
        }
        if estimate.model_id != actual.model_id {
            return Err(ProviderUsageCalibrationInvalidReason::ModelMismatch);
        }
        if estimate.estimated_input_units == 0 {
            return Err(ProviderUsageCalibrationInvalidReason::ZeroEstimate);
        }
        if actual.actual_input_tokens == 0 {
            return Err(ProviderUsageCalibrationInvalidReason::ZeroActualUsage);
        }
        let ratio = u64::from(actual.actual_input_tokens)
            .checked_mul(1_000)
            .ok_or(ProviderUsageCalibrationInvalidReason::ArithmeticOverflow)?
            .div_ceil(u64::from(estimate.estimated_input_units));
        let observed_ratio_millis = u32::try_from(ratio)
            .map_err(|_| ProviderUsageCalibrationInvalidReason::ArithmeticOverflow)?;
        Ok(Self {
            provider_id: estimate.provider_id.clone(),
            model_id: estimate.model_id.clone(),
            estimator_revision: estimate.estimator_revision,
            invocation_id: estimate.invocation_id.clone(),
            estimated_input_units: estimate.estimated_input_units,
            actual_input_tokens: actual.actual_input_tokens,
            observed_ratio_millis,
        })
    }
}

impl ContextBudgetPolicy {
    pub fn legacy_default() -> Self {
        Self {
            max_context_units: Some(LEGACY_DEFAULT_MAX_CONTEXT_UNITS),
            warn_context_percent: LEGACY_WARN_CONTEXT_PERCENT,
            critical_context_percent: LEGACY_CRITICAL_CONTEXT_PERCENT,
            memory_recall_limit: LEGACY_MEMORY_RECALL_LIMIT,
            memory_recall_char_budget: LEGACY_MEMORY_RECALL_CHAR_BUDGET,
            memory_recall_min_score: LEGACY_MEMORY_RECALL_MIN_SCORE,
            tool_rule_prompt_char_cap: LEGACY_TOOL_RULE_PROMPT_CHAR_CAP,
            memory_evidence_limit: LEGACY_MEMORY_EVIDENCE_LIMIT,
            profile_fact_limit: LEGACY_PROFILE_FACT_LIMIT,
            skill_block_limit: LEGACY_SKILL_BLOCK_LIMIT,
            section_budgets: Vec::new(),
            provider_calibration_mode: ProviderCalibrationMode::DiagnosticsOnly,
            hybrid_recall_enabled: false,
            remote_embedding_enabled: false,
            embedding_query_max_chars: DEFAULT_EMBEDDING_QUERY_MAX_CHARS,
            require_vector_triage_evidence: true,
            working_memory_enabled: false,
            working_memory_key_prefix: "working.user.".to_owned(),
            working_memory_limit: 0,
            working_memory_char_budget: 0,
            global_context_planner_shadow_enabled: false,
        }
    }

    pub fn resolve(input: ContextPolicyResolutionInput) -> ResolvedContextBudgetPolicy {
        let mut policy = Self::legacy_default();
        let mut policy_source = ContextPolicySource::ReleaseDefault;
        let mut provider_window_clamped = false;
        let mut unsafe_provider_window_override = false;

        if let Some(provider_max) = input.provider_max_context_units {
            policy.max_context_units = Some(provider_max);
            policy_source = ContextPolicySource::ProviderMetadata;
        }

        if let Some(override_policy) = input.workspace_override {
            policy_source = ContextPolicySource::WorkspaceOverride;
            if let Some(max_context_units) = override_policy.max_context_units {
                if let Some(provider_max) = input.provider_max_context_units {
                    if max_context_units > provider_max
                        && !input.unsafe_allow_exceed_provider_window
                    {
                        policy.max_context_units = Some(provider_max);
                        provider_window_clamped = true;
                    } else {
                        policy.max_context_units = Some(max_context_units);
                        unsafe_provider_window_override = max_context_units > provider_max
                            && input.unsafe_allow_exceed_provider_window;
                    }
                } else {
                    policy.max_context_units = Some(max_context_units);
                }
            }
            if let Some(value) = override_policy.memory_recall_limit {
                policy.memory_recall_limit = value;
            }
            if let Some(value) = override_policy.warn_context_percent {
                policy.warn_context_percent = value;
            }
            if let Some(value) = override_policy.critical_context_percent {
                policy.critical_context_percent = value;
            }
            if let Some(value) = override_policy.memory_recall_char_budget {
                policy.memory_recall_char_budget = value;
            }
            if let Some(value) = override_policy.memory_recall_min_score {
                policy.memory_recall_min_score = value;
            }
            if let Some(value) = override_policy.tool_rule_prompt_char_cap {
                policy.tool_rule_prompt_char_cap = value;
            }
            if let Some(value) = override_policy.memory_evidence_limit {
                policy.memory_evidence_limit = value;
            }
            if let Some(value) = override_policy.profile_fact_limit {
                policy.profile_fact_limit = value;
            }
            if let Some(value) = override_policy.skill_block_limit {
                policy.skill_block_limit = value;
            }
            if let Some(value) = override_policy.hybrid_recall_enabled {
                policy.hybrid_recall_enabled = value;
            }
            if let Some(value) = override_policy.remote_embedding_enabled {
                policy.remote_embedding_enabled = value;
            }
            if let Some(value) = override_policy.embedding_query_max_chars {
                policy.embedding_query_max_chars = value;
            }
            if let Some(value) = override_policy.require_vector_triage_evidence {
                policy.require_vector_triage_evidence = value;
            }
            if let Some(value) = override_policy.working_memory_enabled {
                policy.working_memory_enabled = value;
            }
            if let Some(value) = override_policy.working_memory_key_prefix {
                policy.working_memory_key_prefix = value;
            }
            if let Some(value) = override_policy.working_memory_limit {
                policy.working_memory_limit = value;
            }
            if let Some(value) = override_policy.working_memory_char_budget {
                policy.working_memory_char_budget = value;
            }
            if let Some(value) = override_policy.global_context_planner_shadow_enabled {
                policy.global_context_planner_shadow_enabled = value;
            }
        }

        ResolvedContextBudgetPolicy {
            policy,
            policy_source,
            provider_window_clamped,
            unsafe_provider_window_override,
            degraded_reason: input
                .provider_max_context_units
                .is_none()
                .then(|| "missing_provider_max_context_units".to_owned()),
        }
    }
}

impl Default for ContextBudgetPolicy {
    fn default() -> Self {
        Self::legacy_default()
    }
}
