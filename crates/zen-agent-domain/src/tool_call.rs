use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{session::SessionId, task::TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolCallId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolRuntimeOutcome {
    Succeeded,
    Denied,
    Rejected,
    Failed,
}

impl ToolRuntimeOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "SUCCEEDED",
            Self::Denied => "DENIED",
            Self::Rejected => "REJECTED",
            Self::Failed => "FAILED",
        }
    }
}

pub const UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET: u32 = 2;
pub const VISIBLE_TOOL_NAME_LIST_CAP: usize = 64;
pub const SUGGESTED_EXACT_NAME_LIST_CAP: usize = 16;

/// Returns `(capped_names, remainder, did_you_mean)`.
/// `did_you_mean` is `Some` only when the uncapped filtered list has exactly one entry.
pub fn suggested_exact_tool_names(
    requested_name: &str,
    visible_tool_names: &[String],
) -> (Vec<String>, u32, Option<String>) {
    let dotted = format!("{requested_name}.");
    let underscored = format!("{requested_name}_");
    let filtered: Vec<String> = visible_tool_names
        .iter()
        .filter(|name| {
            name.as_str() != requested_name
                && (name.starts_with(&dotted) || name.starts_with(&underscored))
        })
        .cloned()
        .collect();
    let did_you_mean = if filtered.len() == 1 {
        filtered.first().cloned()
    } else {
        None
    };
    let remainder = filtered
        .len()
        .saturating_sub(SUGGESTED_EXACT_NAME_LIST_CAP) as u32;
    let capped = filtered
        .into_iter()
        .take(SUGGESTED_EXACT_NAME_LIST_CAP)
        .collect::<Vec<_>>();
    (capped, remainder, did_you_mean)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolRuntimeContractKind {
    ApprovalDenied,
    PolicyRejected,
    SandboxRejected,
    ToolFailed,
    ToolSucceeded,
    UnknownOrInvisibleTool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolOutputCompactionRule {
    None,
    ShellOutputHeadTail,
    GitStatusSummary,
    CargoTestSummary,
    JsonFieldPrune,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolOutputReductionTier {
    InlineBudget,
    RuleCompaction,
    MarkdownProjection,
    HardTruncate,
}

impl ToolOutputReductionTier {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::InlineBudget => "inline_budget",
            Self::RuleCompaction => "rule_compaction",
            Self::MarkdownProjection => "markdown_projection",
            Self::HardTruncate => "hard_truncate",
        }
    }
}

impl ToolOutputCompactionRule {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ShellOutputHeadTail => "shell_output_head_tail",
            Self::GitStatusSummary => "git_status_summary",
            Self::CargoTestSummary => "cargo_test_summary",
            Self::JsonFieldPrune => "json_field_prune",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutputCompactionEvidence {
    pub tool_call_id: String,
    pub tool_name: String,
    pub rule: ToolOutputCompactionRule,
    #[serde(default)]
    pub reduction_tier: Option<ToolOutputReductionTier>,
    pub original_byte_count: usize,
    pub compacted_byte_count: usize,
    pub degraded_reason: Option<String>,
}

impl ToolOutputCompactionEvidence {
    pub fn new(
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        rule: ToolOutputCompactionRule,
        original_byte_count: usize,
        compacted_byte_count: usize,
        degraded_reason: Option<String>,
    ) -> Result<Self> {
        let tool_call_id = tool_call_id.into();
        if tool_call_id.trim().is_empty() {
            return Err(anyhow!(
                "tool output compaction evidence tool_call_id must not be empty"
            ));
        }

        let tool_name = tool_name.into();
        if tool_name.trim().is_empty() {
            return Err(anyhow!(
                "tool output compaction evidence tool_name must not be empty"
            ));
        }

        if !matches!(rule, ToolOutputCompactionRule::None)
            && compacted_byte_count > original_byte_count
        {
            return Err(anyhow!(
                "tool output compaction evidence compacted_byte_count must be <= original_byte_count"
            ));
        }

        Ok(Self {
            tool_call_id,
            tool_name,
            rule,
            reduction_tier: None,
            original_byte_count,
            compacted_byte_count,
            degraded_reason,
        })
    }

    pub fn with_reduction_tier(mut self, tier: ToolOutputReductionTier) -> Self {
        self.reduction_tier = Some(tier);
        self
    }

    pub fn bytes_freed(&self) -> usize {
        self.original_byte_count
            .saturating_sub(self.compacted_byte_count)
    }
}

impl ToolRuntimeContractKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApprovalDenied => "approval_denied",
            Self::PolicyRejected => "policy_rejected",
            Self::SandboxRejected => "sandbox_rejected",
            Self::ToolFailed => "tool_failed",
            Self::ToolSucceeded => "tool_succeeded",
            Self::UnknownOrInvisibleTool => "unknown_or_invisible_tool",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolRuntimeMatrixRow {
    pub outcome: ToolRuntimeOutcome,
    pub contract_kind: ToolRuntimeContractKind,
    pub not_executed: bool,
    pub task_terminal_state: &'static str,
    pub assistant_continuation: &'static str,
}

impl ToolRuntimeMatrixRow {
    pub fn approval_denied() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Denied,
            contract_kind: ToolRuntimeContractKind::ApprovalDenied,
            not_executed: true,
            task_terminal_state: "CANCELED",
            assistant_continuation: "denial_only",
        }
    }

    pub fn policy_rejected() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Rejected,
            contract_kind: ToolRuntimeContractKind::PolicyRejected,
            not_executed: true,
            task_terminal_state: "FAILED",
            assistant_continuation: "terminal_error",
        }
    }

    pub fn sandbox_rejected() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Rejected,
            contract_kind: ToolRuntimeContractKind::SandboxRejected,
            not_executed: true,
            task_terminal_state: "FAILED",
            assistant_continuation: "terminal_error",
        }
    }

    pub fn tool_failed() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Failed,
            contract_kind: ToolRuntimeContractKind::ToolFailed,
            not_executed: false,
            task_terminal_state: "FAILED",
            assistant_continuation: "terminal_error",
        }
    }

    pub fn tool_timeout() -> Self {
        Self::tool_failed()
    }

    pub fn partial_output() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Succeeded,
            contract_kind: ToolRuntimeContractKind::ToolSucceeded,
            not_executed: false,
            task_terminal_state: "COMPLETED",
            assistant_continuation: "normal_with_partial_flag",
        }
    }

    /// Documentation contract for recoverable unknown/invisible model tool names.
    /// Not a runtime driver; do not align other Rejected rows to this shape.
    pub fn unknown_or_invisible_tool() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Rejected,
            contract_kind: ToolRuntimeContractKind::UnknownOrInvisibleTool,
            not_executed: true,
            task_terminal_state: "EXECUTING",
            assistant_continuation: "tool_result_retry",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolCallLifecycleState {
    Requested,
    Running,
    Succeeded,
    Failed,
    Denied,
}

impl ToolCallLifecycleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Requested => "REQUESTED",
            Self::Running => "RUNNING",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Denied => "DENIED",
        }
    }

    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Requested, Self::Running)
                | (Self::Requested, Self::Denied)
                | (Self::Running, Self::Succeeded)
                | (Self::Running, Self::Failed)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub tool_call_id: ToolCallId,
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub tool_name: String,
    pub input_json: String,
    pub lifecycle_state: ToolCallLifecycleState,
    pub output_json: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
