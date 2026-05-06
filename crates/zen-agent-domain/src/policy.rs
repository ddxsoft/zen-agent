use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyDecisionOutcome {
    Allow,
    RequireApproval,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPolicyRequest {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub estimated_tool_units: u32,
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
        }
    }

    pub fn test_tool(tool_name: &str) -> Self {
        Self::for_tool("workspace-1", "session-1", "task-1", tool_name, 1)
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
