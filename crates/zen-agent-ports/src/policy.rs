use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    PolicyDecision, PromptGuardSourceKind, PromptGuardVerdict, ToolPolicyRequest,
};

#[async_trait]
pub trait PolicyEvaluatorPort: Send + Sync {
    async fn evaluate_tool_request(&self, request: ToolPolicyRequest) -> Result<PolicyDecision>;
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
