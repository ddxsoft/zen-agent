use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

use crate::{ToolBackend, ToolRiskClass, ToolSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolApprovalMode {
    Allow,
    ApproveSession,
    ApproveOnce,
    ApproveMaintainer,
}

impl ToolApprovalMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::ApproveSession => "approve_session",
            Self::ApproveOnce => "approve_once",
            Self::ApproveMaintainer => "approve_maintainer",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyDecisionOutcome {
    Allow,
    RequireApproval,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptGuardVerdictOutcome {
    Allow,
    Review,
    Block,
}

impl PromptGuardVerdictOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::Review => "REVIEW",
            Self::Block => "BLOCK",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptGuardReasonCode {
    Safe,
    PossiblePromptInjection,
    InstructionOverride,
    ToolResultReentryRisk,
    ChannelSourceRisk,
    SchedulePromptRisk,
}

impl PromptGuardReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::PossiblePromptInjection => "possible_prompt_injection",
            Self::InstructionOverride => "instruction_override",
            Self::ToolResultReentryRisk => "tool_result_reentry_risk",
            Self::ChannelSourceRisk => "channel_source_risk",
            Self::SchedulePromptRisk => "schedule_prompt_risk",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptGuardSourceKind {
    UserPrompt,
    ChannelIngress,
    ScheduleIntent,
    ScheduledAutomationPrompt,
    ToolResultReentry,
}

impl PromptGuardSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserPrompt => "USER_PROMPT",
            Self::ChannelIngress => "CHANNEL_INGRESS",
            Self::ScheduleIntent => "SCHEDULE_INTENT",
            Self::ScheduledAutomationPrompt => "SCHEDULED_AUTOMATION_PROMPT",
            Self::ToolResultReentry => "TOOL_RESULT_REENTRY",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptGuardVerdict {
    pub outcome: PromptGuardVerdictOutcome,
    pub reason_code: PromptGuardReasonCode,
    pub source_kind: PromptGuardSourceKind,
    pub score: u8,
    pub detail: String,
}

impl PromptGuardVerdict {
    pub fn new(
        outcome: PromptGuardVerdictOutcome,
        reason_code: PromptGuardReasonCode,
        source_kind: PromptGuardSourceKind,
        score: u8,
        detail: impl Into<String>,
    ) -> Result<Self> {
        let detail = detail.into();
        if score > 100 {
            return Err(anyhow!("prompt guard score must be <= 100"));
        }
        if detail.trim().is_empty() {
            return Err(anyhow!("prompt guard detail must not be empty"));
        }

        Ok(Self {
            outcome,
            reason_code,
            source_kind,
            score,
            detail,
        })
    }

    pub fn allow(source_kind: PromptGuardSourceKind, detail: impl Into<String>) -> Result<Self> {
        Self::new(
            PromptGuardVerdictOutcome::Allow,
            PromptGuardReasonCode::Safe,
            source_kind,
            0,
            detail,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPolicyRequest {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub estimated_tool_units: u32,
    #[serde(default)]
    pub mcp_risk_class: Option<String>,
    #[serde(default)]
    pub mcp_grant_verified: bool,
    #[serde(default)]
    pub mcp_grant_reason: Option<String>,
    /// Server-populated registry facts, never populated from model arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_class: Option<ToolRiskClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_backend: Option<ToolBackend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_config_digest: Option<String>,
}

impl ToolPolicyRequest {
    pub fn for_tool(
        workspace_id: impl Into<String>,
        session_id: impl Into<String>,
        task_id: impl Into<String>,
        tool_name: impl Into<String>,
        estimated_tool_units: u32,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            session_id: session_id.into(),
            task_id: task_id.into(),
            tool_name: tool_name.into(),
            estimated_tool_units,
            mcp_risk_class: None,
            mcp_grant_verified: false,
            mcp_grant_reason: None,
            risk_class: None,
            registered_backend: None,
            execution_config_digest: None,
        }
    }

    pub fn test_tool(tool_name: &str) -> Self {
        Self::for_tool("workspace-1", "session-1", "task-1", tool_name, 1)
    }

    pub fn with_registered_tool(mut self, tool: &ToolSpec) -> Self {
        self.risk_class = None;
        self.registered_backend = None;
        self.execution_config_digest = None;
        if tool.name == self.tool_name {
            self.risk_class = tool.effective_risk_class();
            self.registered_backend = Some(tool.backend.clone());
        }
        self
    }

    pub fn with_mcp_risk_class(mut self, risk_class: impl Into<String>) -> Self {
        self.mcp_risk_class = Some(risk_class.into());
        self
    }

    pub fn with_mcp_grant_verified(mut self, verified: bool) -> Self {
        self.mcp_grant_verified = verified;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDecision {
    pub tool_name: String,
    pub outcome: PolicyDecisionOutcome,
    pub reason: String,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub risk_reason: Option<String>,
    pub approval_pattern_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_class: Option<ToolRiskClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_mode: Option<ToolApprovalMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_revision: Option<String>,
}

impl PolicyDecision {
    pub fn allow(tool_name: &str, reason: &str) -> Self {
        Self {
            tool_name: tool_name.to_owned(),
            outcome: PolicyDecisionOutcome::Allow,
            reason: reason.to_owned(),
            sandbox_profile_name: "NO_EXTERNAL_ACCESS".to_owned(),
            estimated_tool_units: 1,
            risk_reason: None,
            approval_pattern_key: None,
            risk_class: None,
            approval_mode: None,
            policy_revision: None,
        }
    }

    pub fn require_approval(tool_name: &str, reason: &str) -> Self {
        Self {
            tool_name: tool_name.to_owned(),
            outcome: PolicyDecisionOutcome::RequireApproval,
            reason: reason.to_owned(),
            sandbox_profile_name: "NO_EXTERNAL_ACCESS".to_owned(),
            estimated_tool_units: 1,
            risk_reason: None,
            approval_pattern_key: None,
            risk_class: None,
            approval_mode: None,
            policy_revision: None,
        }
    }

    pub fn deny(tool_name: &str, reason: &str) -> Self {
        Self {
            tool_name: tool_name.to_owned(),
            outcome: PolicyDecisionOutcome::Deny,
            reason: reason.to_owned(),
            sandbox_profile_name: "NO_EXTERNAL_ACCESS".to_owned(),
            estimated_tool_units: 1,
            risk_reason: None,
            approval_pattern_key: None,
            risk_class: None,
            approval_mode: None,
            policy_revision: None,
        }
    }

    pub fn allow_with_sandbox(tool_name: &str, reason: &str, sandbox_profile_name: &str) -> Self {
        let mut decision = Self::allow(tool_name, reason);
        decision.sandbox_profile_name = sandbox_profile_name.to_owned();
        decision
    }

    pub fn require_approval_with_sandbox(
        tool_name: &str,
        reason: &str,
        sandbox_profile_name: &str,
    ) -> Self {
        let mut decision = Self::require_approval(tool_name, reason);
        decision.sandbox_profile_name = sandbox_profile_name.to_owned();
        decision
    }

    pub fn with_risk(mut self, risk_reason: impl Into<String>) -> Self {
        self.risk_reason = Some(risk_reason.into());
        self
    }

    pub fn with_pattern_key(mut self, pattern_key: impl Into<String>) -> Self {
        self.approval_pattern_key = Some(pattern_key.into());
        self
    }
}
