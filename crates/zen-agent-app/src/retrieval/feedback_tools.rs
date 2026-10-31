use super::{
    contract::{parse_retrieval_input, RetrievalToolInput},
    runtime::RetrievalRuntime,
};
use crate::session::cancellation::TurnExecutionContext;
use zen_agent_ports::{ToolExecutionRequest, ToolExecutionResult};

impl RetrievalRuntime {
    pub(crate) async fn execute_feedback_tool(
        &self,
        request: ToolExecutionRequest,
        turn: Option<&TurnExecutionContext>,
    ) -> ToolExecutionResult {
        let result = async {
            let deps = self
                .knowledge_feedback
                .as_ref()
                .filter(|d| d.enabled())
                .ok_or_else(|| anyhow::anyhow!("knowledge.feedback_disabled"))?;
            let owner = super::knowledge_tracking::tool_owner(&request.context, turn)
                .ok_or_else(|| anyhow::anyhow!("knowledge.feedback_scope_denied"))?;
            self.knowledge
                .tool_scope(&request.context)
                .await
                .map_err(|_| anyhow::anyhow!("knowledge.feedback_scope_denied"))?;
            anyhow::ensure!(
                request
                    .context
                    .sandbox_profile
                    .allows(zen_agent_domain::SandboxCapability::FilesystemRead),
                "knowledge.feedback_scope_denied"
            );
            match parse_retrieval_input(&request.tool_name, &request.input_json)
                .map_err(|_| anyhow::anyhow!("knowledge.feedback_invalid_input"))?
            {
                RetrievalToolInput::KnowledgeFeedback(input) => Ok(serde_json::to_value(
                    deps.service.agent_feedback(&owner, &input).await?,
                )?),
                RetrievalToolInput::KnowledgeUsage(input) => Ok(serde_json::to_value(
                    deps.service.usage(&owner, input.days).await?,
                )?),
                _ => anyhow::bail!("knowledge.feedback_invalid_tool"),
            }
        };
        let cancel = turn.map(|t| t.cancellation_token()).unwrap_or_default();
        let outcome = tokio::select! {
            _=cancel.cancelled()=>Err(anyhow::anyhow!("knowledge.feedback_cancelled")),
            r=tokio::time::timeout(std::time::Duration::from_secs(2),result)=>r.unwrap_or_else(|_|Err(anyhow::anyhow!("knowledge.feedback_timeout"))),
        };
        match outcome {
            Ok(value) => ToolExecutionResult::succeeded(value.to_string()),
            Err(error) => {
                let code = error.to_string();
                let code = if code.starts_with("knowledge.feedback_")
                    && code.len() <= 96
                    && code
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b"._".contains(&b))
                {
                    code
                } else {
                    "knowledge.feedback_store_unavailable".into()
                };
                ToolExecutionResult::failed_with_evidence(
                    code.clone(),
                    serde_json::json!({"state":"failed","reason_code":code,"dispatched":false})
                        .to_string(),
                )
            }
        }
    }
}
