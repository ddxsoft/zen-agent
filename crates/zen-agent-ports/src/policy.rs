use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{PolicyDecision, ToolPolicyRequest};

#[async_trait]
pub trait PolicyEvaluatorPort: Send + Sync {
    async fn evaluate_tool_request(&self, request: ToolPolicyRequest) -> Result<PolicyDecision>;
}
