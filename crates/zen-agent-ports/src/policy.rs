use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    PolicyDecision, PromptGuardSourceKind, PromptGuardVerdict, ToolPolicyRequest, ToolRiskClass,
    ToolSpec,
};

#[async_trait]
pub trait PolicyEvaluatorPort: Send + Sync {
    /// Snapshot from the policy instance actually used for admission.
    fn team_policy_summary(&self) -> Option<zen_agent_domain::TeamPolicySummary> {
        None
    }
    async fn evaluate_tool_request(&self, request: ToolPolicyRequest) -> Result<PolicyDecision>;

    /// Project trusted registry metadata with the same startup policy used by
    /// admission. Personal policies keep their existing catalog unchanged.
    fn registered_risk_class(&self, tool: &ToolSpec) -> Option<ToolRiskClass> {
        tool.risk_class
    }

    fn policy_revision(&self) -> Option<&str> {
        None
    }

    /// Revision of the rule that explicitly permits research authorization to
    /// cover this approval decision. The decision must come from this evaluator.
    fn web_research_policy_revision(&self, _decision: &PolicyDecision) -> Option<&str> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptGuardRequest {
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub source_kind: PromptGuardSourceKind,
    pub source_text: String,
}

#[async_trait]
pub trait PromptGuardPort: Send + Sync {
    async fn evaluate_prompt(&self, request: PromptGuardRequest) -> Result<PromptGuardVerdict>;
}
