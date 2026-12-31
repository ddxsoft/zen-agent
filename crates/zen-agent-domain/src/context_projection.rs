use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, ToolOutputCompactionEvidence};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionTriggerReason {
    ThresholdExceeded,
}

impl CompressionTriggerReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ThresholdExceeded => "threshold_exceeded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionLifecycleSource {
    None,
    Rebuilt,
    Persisted,
    Degraded,
}

impl ProjectionLifecycleSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Rebuilt => "rebuilt",
            Self::Persisted => "persisted",
            Self::Degraded => "degraded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompressionLayer {
    None,
    ToolOutputCompaction,
    PromptReplay,
    Microcompact,
    SessionMemoryCheckpoint,
    ReactiveRetryCompaction,
}

impl CompressionLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ToolOutputCompaction => "tool_output_compaction",
            Self::PromptReplay => "prompt_replay",
            Self::Microcompact => "microcompact",
            Self::SessionMemoryCheckpoint => "session_memory_checkpoint",
            Self::ReactiveRetryCompaction => "reactive_retry_compaction",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlmCompactionMode {
    Deterministic,
    LlmAssisted,
    Fallback,
}

impl LlmCompactionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deterministic => "deterministic",
            Self::LlmAssisted => "llm_assisted",
            Self::Fallback => "fallback",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlmCompactionFallbackPolicy {
    Deterministic,
    Reject,
}

impl LlmCompactionFallbackPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deterministic => "deterministic",
            Self::Reject => "reject",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlmCompactionAttemptState {
    Disabled,
    Prepared,
    Succeeded,
    FellBack,
    Rejected,
}

impl LlmCompactionAttemptState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Prepared => "prepared",
            Self::Succeeded => "succeeded",
            Self::FellBack => "fell_back",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlmCompactionValidationFailure {
    EmptySummary,
    OutputOversize,
    UnsafeSecretLikeOutput,
    ToolCallRequested,
}

impl LlmCompactionValidationFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmptySummary => "empty_summary",
            Self::OutputOversize => "output_oversize",
            Self::UnsafeSecretLikeOutput => "unsafe_secret_like_output",
            Self::ToolCallRequested => "tool_call_requested",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmCompactionPolicy {
    pub enabled: bool,
    pub mode: LlmCompactionMode,
    pub max_input_units: u32,
    pub max_output_units: u32,
    pub timeout_ms: u64,
    pub min_pressure_state: String,
    pub fallback: LlmCompactionFallbackPolicy,
}

impl Default for LlmCompactionPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: LlmCompactionMode::Deterministic,
            max_input_units: 4096,
            max_output_units: 1024,
            timeout_ms: 3_000,
            min_pressure_state: "WARN".to_owned(),
            fallback: LlmCompactionFallbackPolicy::Deterministic,
        }
    }
}

impl LlmCompactionPolicy {
    pub fn validate(&self) -> Result<()> {
        if self.max_input_units == 0 {
            return Err(anyhow!("llm compaction max_input_units must be > 0"));
        }
        if self.max_output_units == 0 {
            return Err(anyhow!("llm compaction max_output_units must be > 0"));
        }
        if self.max_output_units >= self.max_input_units {
            return Err(anyhow!(
                "llm compaction max_output_units must be < max_input_units"
            ));
        }
        if self.timeout_ms == 0 {
            return Err(anyhow!("llm compaction timeout_ms must be > 0"));
        }
        if self.min_pressure_state.trim().is_empty() {
            return Err(anyhow!(
                "llm compaction min_pressure_state must not be empty"
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlmCompactionBreakerState {
    Closed,
    Open,
    HalfOpen,
    OperatorDisabled,
}

impl LlmCompactionBreakerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Open => "open",
            Self::HalfOpen => "half_open",
            Self::OperatorDisabled => "operator_disabled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlmCompactionBreakerReason {
    ProviderTimeout,
    ProviderUnavailable,
    ProviderAuthFailed,
    ProviderPromptTooLong,
    UnsafeOutput,
    OutputOversize,
    CostOverrun,
    ConsecutiveFailures,
    OperatorDisabled,
}

impl LlmCompactionBreakerReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProviderTimeout => "provider_timeout",
            Self::ProviderUnavailable => "provider_unavailable",
            Self::ProviderAuthFailed => "provider_auth_failed",
            Self::ProviderPromptTooLong => "provider_prompt_too_long",
            Self::UnsafeOutput => "unsafe_output",
            Self::OutputOversize => "output_oversize",
            Self::CostOverrun => "cost_overrun",
            Self::ConsecutiveFailures => "consecutive_failures",
            Self::OperatorDisabled => "operator_disabled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmCompactionBreakerPolicy {
    pub failure_threshold: u32,
    pub open_cooldown_seconds: u64,
    pub max_attempt_cost_micros: Option<u64>,
}

impl Default for LlmCompactionBreakerPolicy {
    fn default() -> Self {
        Self {
            failure_threshold: 3,
            open_cooldown_seconds: 60,
            max_attempt_cost_micros: None,
        }
    }
}

impl LlmCompactionBreakerPolicy {
    pub fn validate(&self) -> Result<()> {
        if self.failure_threshold == 0 {
            return Err(anyhow!(
                "llm compaction breaker failure_threshold must be > 0"
            ));
        }
        if self.open_cooldown_seconds == 0 {
            return Err(anyhow!(
                "llm compaction breaker open_cooldown_seconds must be > 0"
            ));
        }
        if self.max_attempt_cost_micros == Some(0) {
            return Err(anyhow!(
                "llm compaction breaker max_attempt_cost_micros must be > 0"
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LlmCompactionAttemptId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmCompactionBreakerRecord {
    pub session_id: SessionId,
    pub state: LlmCompactionBreakerState,
    pub reason: Option<LlmCompactionBreakerReason>,
    pub consecutive_failures: u32,
    pub opened_at: Option<OffsetDateTime>,
    pub half_open_probe_started_at: Option<OffsetDateTime>,
    pub latest_attempt_id: Option<LlmCompactionAttemptId>,
    pub updated_at: OffsetDateTime,
}

impl LlmCompactionBreakerRecord {
    pub fn new(session_id: SessionId, enabled: bool, now: OffsetDateTime) -> Self {
        Self {
            session_id,
            state: if enabled {
                LlmCompactionBreakerState::Closed
            } else {
                LlmCompactionBreakerState::OperatorDisabled
            },
            reason: (!enabled).then_some(LlmCompactionBreakerReason::OperatorDisabled),
            consecutive_failures: 0,
            opened_at: None,
            half_open_probe_started_at: None,
            latest_attempt_id: None,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.state == LlmCompactionBreakerState::OperatorDisabled
            && self.reason != Some(LlmCompactionBreakerReason::OperatorDisabled)
        {
            return Err(anyhow!(
                "operator_disabled breaker must carry operator_disabled reason"
            ));
        }
        if self.state == LlmCompactionBreakerState::Open && self.opened_at.is_none() {
            return Err(anyhow!("open breaker must carry opened_at"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmCompactionAttemptRecord {
    pub attempt_id: LlmCompactionAttemptId,
    pub session_id: SessionId,
    pub checkpoint_id: Option<CompactionCheckpointId>,
    pub layer: CompressionLayer,
    pub mode: LlmCompactionMode,
    pub provider_label: Option<String>,
    pub model_label: Option<String>,
    pub input_units: u32,
    pub output_units: u32,
    pub result_state: LlmCompactionAttemptState,
    pub fallback_reason: Option<String>,
    pub validation_failure: Option<LlmCompactionValidationFailure>,
    pub breaker_reason: Option<LlmCompactionBreakerReason>,
    pub cost_micros: Option<u64>,
    pub created_at: OffsetDateTime,
}

impl LlmCompactionAttemptRecord {
    /// Optional telemetry labels must be checked before they enter a record.
    pub fn accepts_label(value: &str) -> bool {
        validate_attempt_label("label", Some(value)).is_ok()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        session_id: SessionId,
        layer: CompressionLayer,
        mode: LlmCompactionMode,
        provider_label: Option<String>,
        model_label: Option<String>,
        input_units: u32,
        output_units: u32,
        result_state: LlmCompactionAttemptState,
        fallback_reason: Option<String>,
        validation_failure: Option<LlmCompactionValidationFailure>,
        breaker_reason: Option<LlmCompactionBreakerReason>,
        cost_micros: Option<u64>,
        checkpoint_id: Option<CompactionCheckpointId>,
    ) -> Result<Self> {
        let record = Self {
            attempt_id: LlmCompactionAttemptId(Uuid::new_v4()),
            session_id,
            checkpoint_id,
            layer,
            mode,
            provider_label,
            model_label,
            input_units,
            output_units,
            result_state,
            fallback_reason,
            validation_failure,
            breaker_reason,
            cost_micros,
            created_at: OffsetDateTime::now_utc(),
        };
        record.validate()?;
        Ok(record)
    }

    pub fn validate(&self) -> Result<()> {
        if self.input_units == 0 {
            return Err(anyhow!("llm compaction attempt input_units must be > 0"));
        }
        if self.output_units > self.input_units {
            return Err(anyhow!(
                "llm compaction attempt output_units must be <= input_units"
            ));
        }
        validate_attempt_label("provider_label", self.provider_label.as_deref())?;
        validate_attempt_label("model_label", self.model_label.as_deref())?;
        validate_attempt_label("fallback_reason", self.fallback_reason.as_deref())?;
        Ok(())
    }
}

fn validate_attempt_label(field: &str, value: Option<&str>) -> Result<()> {
    let Some(value) = value else {
        return Ok(());
    };
    if value.trim().is_empty() {
        return Err(anyhow!("llm compaction attempt {field} must not be empty"));
    }
    if value.chars().count() > 128 {
        return Err(anyhow!(
            "llm compaction attempt {field} must be at most 128 characters"
        ));
    }
    let normalized = value.to_ascii_lowercase();
    if normalized.contains("sk-")
        || normalized.contains("api_key=")
        || normalized.contains("token=")
        || normalized.contains("secret=")
    {
        return Err(anyhow!(
            "llm compaction attempt {field} contains secret-like content"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionContextProjectionId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CompactionCheckpointId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionCheckpointEvidence {
    pub checkpoint_id: CompactionCheckpointId,
    pub session_id: SessionId,
    pub layer: CompressionLayer,
    pub trigger_reason: String,
    pub source_sequence_start: i64,
    pub source_sequence_end: i64,
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub input_units: usize,
    pub output_units: usize,
    pub retention_policy: String,
    pub dropped_policy: String,
    pub created_at: OffsetDateTime,
    pub source_projection_id: Option<String>,
    pub retry_attempt_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionCheckpointRecord {
    pub evidence: CompactionCheckpointEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionContextProjectionRecord {
    pub projection_id: SessionContextProjectionId,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub through_sequence_no: i64,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub source_event_count: usize,
    pub compression_reason: String,
    pub compressed_transcript: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolOutputContextProjectionId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutputContextProjectionRecord {
    pub projection_id: ToolOutputContextProjectionId,
    pub session_id: SessionId,
    pub task_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub original_output_json: String,
    pub compacted_output_json: String,
    pub evidence: ToolOutputCompactionEvidence,
    pub created_at: OffsetDateTime,
}

impl SessionContextProjectionRecord {
    #[allow(clippy::too_many_arguments)]
    pub fn new_for_compression(
        session_id: SessionId,
        workspace_id: String,
        source_first_sequence_no: i64,
        source_last_sequence_no: i64,
        source_event_count: usize,
        compression_reason: String,
        compressed_transcript: String,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            projection_id: SessionContextProjectionId(Uuid::new_v4()),
            session_id,
            workspace_id,
            through_sequence_no: source_last_sequence_no,
            source_first_sequence_no,
            source_last_sequence_no,
            source_event_count,
            compression_reason,
            compressed_transcript,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.through_sequence_no < 1 {
            return Err(anyhow!(
                "session context projection through_sequence_no must be >= 1"
            ));
        }

        if self.source_first_sequence_no < 1 {
            return Err(anyhow!(
                "session context projection source_first_sequence_no must be >= 1"
            ));
        }

        if self.source_last_sequence_no < self.source_first_sequence_no {
            return Err(anyhow!(
                "session context projection source_last_sequence_no must be >= source_first_sequence_no"
            ));
        }

        if self.through_sequence_no != self.source_last_sequence_no {
            return Err(anyhow!(
                "session context projection through_sequence_no must equal source_last_sequence_no"
            ));
        }

        if self.source_event_count == 0 {
            return Err(anyhow!(
                "session context projection source_event_count must be > 0"
            ));
        }

        if self.compression_reason.trim().is_empty() {
            return Err(anyhow!(
                "session context projection compression_reason must not be empty"
            ));
        }

        Ok(())
    }
}

impl CompactionCheckpointRecord {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        session_id: SessionId,
        layer: CompressionLayer,
        trigger_reason: impl Into<String>,
        source_sequence_start: i64,
        source_sequence_end: i64,
        input_bytes: usize,
        output_bytes: usize,
        input_units: usize,
        output_units: usize,
        retention_policy: impl Into<String>,
        dropped_policy: impl Into<String>,
        source_projection_id: Option<String>,
        retry_attempt_id: Option<String>,
    ) -> Result<Self> {
        let record = Self {
            evidence: CompactionCheckpointEvidence {
                checkpoint_id: CompactionCheckpointId(Uuid::new_v4()),
                session_id,
                layer,
                trigger_reason: trigger_reason.into(),
                source_sequence_start,
                source_sequence_end,
                input_bytes,
                output_bytes,
                input_units,
                output_units,
                retention_policy: retention_policy.into(),
                dropped_policy: dropped_policy.into(),
                created_at: OffsetDateTime::now_utc(),
                source_projection_id,
                retry_attempt_id,
            },
        };
        record.validate()?;
        Ok(record)
    }

    pub fn validate(&self) -> Result<()> {
        let evidence = &self.evidence;
        if evidence.source_sequence_start < 1 {
            return Err(anyhow!(
                "compaction checkpoint source_sequence_start must be >= 1"
            ));
        }
        if evidence.source_sequence_end < evidence.source_sequence_start {
            return Err(anyhow!(
                "compaction checkpoint source_sequence_end must be >= source_sequence_start"
            ));
        }
        if evidence.trigger_reason.trim().is_empty() {
            return Err(anyhow!(
                "compaction checkpoint trigger_reason must not be empty"
            ));
        }
        if evidence.input_bytes == 0 {
            return Err(anyhow!("compaction checkpoint input_bytes must be > 0"));
        }
        if evidence.output_bytes > evidence.input_bytes {
            return Err(anyhow!(
                "compaction checkpoint output_bytes must be <= input_bytes"
            ));
        }
        if evidence.input_units == 0 {
            return Err(anyhow!("compaction checkpoint input_units must be > 0"));
        }
        if evidence.output_units > evidence.input_units {
            return Err(anyhow!(
                "compaction checkpoint output_units must be <= input_units"
            ));
        }
        if evidence.retention_policy.trim().is_empty() {
            return Err(anyhow!(
                "compaction checkpoint retention_policy must not be empty"
            ));
        }
        if evidence.dropped_policy.trim().is_empty() {
            return Err(anyhow!(
                "compaction checkpoint dropped_policy must not be empty"
            ));
        }
        Ok(())
    }
}

impl ToolOutputContextProjectionRecord {
    pub fn new(
        session_id: SessionId,
        task_id: impl Into<String>,
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        original_output_json: impl Into<String>,
        compacted_output_json: impl Into<String>,
        evidence: ToolOutputCompactionEvidence,
    ) -> Result<Self> {
        let task_id = task_id.into();
        if task_id.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection task_id must not be empty"
            ));
        }

        let tool_call_id = tool_call_id.into();
        if tool_call_id.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection tool_call_id must not be empty"
            ));
        }

        let tool_name = tool_name.into();
        if tool_name.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection tool_name must not be empty"
            ));
        }

        let original_output_json = original_output_json.into();
        let compacted_output_json = compacted_output_json.into();
        if original_output_json.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection original_output_json must not be empty"
            ));
        }
        if compacted_output_json.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection compacted_output_json must not be empty"
            ));
        }
        if evidence.tool_call_id != tool_call_id {
            return Err(anyhow!(
                "tool output context projection evidence tool_call_id must match record tool_call_id"
            ));
        }
        if evidence.tool_name != tool_name {
            return Err(anyhow!(
                "tool output context projection evidence tool_name must match record tool_name"
            ));
        }

        Ok(Self {
            projection_id: ToolOutputContextProjectionId(Uuid::new_v4()),
            session_id,
            task_id,
            tool_call_id,
            tool_name,
            original_output_json,
            compacted_output_json,
            evidence,
            created_at: OffsetDateTime::now_utc(),
        })
    }
}
