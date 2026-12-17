//! Read-only unit-economics / operational metrics report vocabulary (v0.30.4).
//!
//! Every field is an aggregate number or a bounded identifier label; the report
//! never carries prompt text, tool output text, paths, or credentials.

use serde::{Deserialize, Serialize};

/// Canonical schema version of the exported ops metrics report.
pub const OPS_METRICS_SCHEMA_VERSION: &str = "zen.ops.metrics/v1";

/// Optional narrowing filter for one ops metrics export.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpsMetricsFilter {
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub intent_id: Option<String>,
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub until: Option<String>,
}

/// Internal/provider token aggregation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmUsageMetrics {
    pub model_calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub by_provider_model: Vec<ProviderModelUsageSummary>,
}

/// Per provider/model token aggregation row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderModelUsageSummary {
    pub provider: String,
    pub model: String,
    pub calls: u64,
    pub total_tokens: u64,
}

/// Human approval gate and wait-time telemetry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HumanInteractionMetrics {
    pub approval_requests_total: u64,
    pub approval_approved_once: u64,
    pub approval_approved_session: u64,
    pub approval_denied: u64,
    pub approval_reused_or_auto: u64,
    pub approval_wait_ms_total: u64,
    pub approval_wait_ms_p50: u64,
    pub approval_wait_ms_max: u64,
    pub pending_approvals: u64,
}

/// Pause/stop reason breakdown for autonomy accounting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseReasonBreakdown {
    pub approval_gate: u64,
    pub stop_directive: u64,
    pub user_cancel: u64,
    pub runtime_error: u64,
}

/// Autonomy duration and pause accounting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutonomyMetrics {
    pub turns_completed: u64,
    pub turns_interrupted_or_cancelled: u64,
    pub turns_failed: u64,
    pub autonomous_active_ms_total: u64,
    pub max_continuous_autonomous_ms: u64,
    pub pause_reasons: PauseReasonBreakdown,
}

/// Managed-program execution and recovery telemetry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedProgramMetrics {
    pub runs_total: u64,
    pub read_runs: u64,
    pub write_runs: u64,
    pub succeeded: u64,
    pub outcome_unknown: u64,
    pub recovered: u64,
    pub reconcile_blocked_writes: u64,
    pub async_promotions: u64,
    pub program_elapsed_ms_total: u64,
}

/// Per `(skill, package version, manifest, provider, model)` attribution row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillVersionAttributionSummary {
    pub skill_name: String,
    pub package_version: String,
    pub manifest_sha256: String,
    pub provider: String,
    pub model: String,
    pub task_count: u64,
    pub total_tokens: u64,
    pub program_runs_succeeded: u64,
    pub program_runs_failed_or_unknown: u64,
}

/// Complete `zen.ops.metrics/v1` report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpsMetricsReport {
    pub schema_version: String,
    pub generated_at: String,
    pub filter: OpsMetricsFilter,
    pub llm_usage: LlmUsageMetrics,
    pub human_interaction: HumanInteractionMetrics,
    pub autonomy: AutonomyMetrics,
    pub managed_programs: ManagedProgramMetrics,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_skill_version: Vec<SkillVersionAttributionSummary>,
    #[serde(default)]
    pub truncated: bool,
}
