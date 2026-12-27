//! Registered read-only MCP dispatch; no model, session, task, or turn creation.
use async_trait::async_trait;
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use zen_agent_domain::mobile_access::{
    AccessError, AccessResult, ToolBinding, TrustedReadonlyIngress,
};
use zen_agent_domain::{
    PolicyDecision, PolicyDecisionOutcome, SandboxProfile, ToolAvailability, ToolBackend,
    ToolPermissionLevel, ToolPolicyRequest, ToolSource, ToolSpec,
};
use zen_agent_ports::mobile_access::ReadonlyToolDispatchPort;
use zen_agent_ports::{
    PolicyEvaluatorPort, ToolExecutionContext, ToolExecutionRequest, ToolExecutionResult,
    ToolExecutorPort, ToolRegistryPort,
};

pub(crate) async fn readonly_policy_decision(
    policy: &dyn PolicyEvaluatorPort,
    tool: &ToolSpec,
    mut request: ToolPolicyRequest,
) -> anyhow::Result<PolicyDecision> {
    if tool.source != ToolSource::Mcp
        || tool.backend != ToolBackend::Mcp
        || tool.permission_level != ToolPermissionLevel::Read
        || tool.availability != ToolAvailability::Available
    {
        return Ok(PolicyDecision::deny(
            &request.tool_name,
            "registered read-only MCP tool required",
        ));
    }
    request.mcp_risk_class = Some("read_only".into());
    policy.evaluate_tool_request(request.with_registered_tool(tool)).await
}
#[derive(Clone)]
pub struct ReadonlyDispatcher {
    registry: Arc<dyn ToolRegistryPort>,
    policy: Arc<dyn PolicyEvaluatorPort>,
    executor: Arc<dyn ToolExecutorPort>,
    workspace_root: PathBuf,
}
impl ReadonlyDispatcher {
    pub fn new(
        registry: Arc<dyn ToolRegistryPort>,
        policy: Arc<dyn PolicyEvaluatorPort>,
        executor: Arc<dyn ToolExecutorPort>,
        workspace_root: PathBuf,
    ) -> Self {
        Self {
            registry,
            policy,
            executor,
            workspace_root,
        }
    }
}
#[async_trait]
impl ReadonlyToolDispatchPort for ReadonlyDispatcher {
    async fn execute(
        &self,
        b: &ToolBinding,
        args: Value,
        ingress: TrustedReadonlyIngress,
    ) -> AccessResult<ToolExecutionResult> {
        let denied = || AccessError::new("tool_not_available", 403, false);
        let root = std::fs::canonicalize(&self.workspace_root).map_err(|_| denied())?;
        if std::fs::canonicalize(ingress.authorization_root()).map_err(|_| denied())? != root {
            return Err(denied());
        }
        let name = b.normalized_tool_name();
        let tool = self
            .registry
            .get_tool(&name)
            .await
            .map_err(|_| AccessError::new("tool_unavailable", 503, true))?
            .ok_or_else(denied)?;
        if tool.name != name
            || !tool
                .required_sandbox_capabilities
                .iter()
                .any(|c| c == "mcp_http")
        {
            return Err(denied());
        }
        let request = ToolPolicyRequest::for_tool(
            ingress.workspace_id(),
            ingress.invocation_id(),
            ingress.invocation_id(),
            name.clone(),
            1,
        );
        let decision = readonly_policy_decision(self.policy.as_ref(), &tool, request)
            .await
            .map_err(|_| AccessError::new("policy_unavailable", 503, true))?;
        if decision.outcome != PolicyDecisionOutcome::Allow
            || decision.sandbox_profile_name != "NO_EXTERNAL_ACCESS"
        {
            return Err(denied());
        }
        self.executor
            .execute_tool(ToolExecutionRequest {
                tool_name: name,
                input_json: args.to_string(),
                backend: Some(ToolBackend::Mcp),
                max_result_bytes: None,
                context: ToolExecutionContext {
                    workspace_id: ingress.workspace_id().into(),
                    session_id: ingress.invocation_id().into(),
                    task_id: ingress.invocation_id().into(),
                    authorization_root: root.clone(),
                    working_directory: root,
                    sandbox_profile: SandboxProfile::no_external_access(),
                },
            })
            .await
            .map_err(|error| {
                error
                    .downcast_ref::<AccessError>()
                    .cloned()
                    .unwrap_or_else(|| AccessError::new("tool_unavailable", 503, true))
            })
    }
}

/// Optional, trusted authority configuration shared by Agent and direct calls.
#[derive(Clone)]
pub struct ResultAdmissionConfig {
    pub execution_gate: Arc<zen_agent_adapters::mobile_access::execution::ToolExecutionGate>,
    pub bindings: Arc<dyn zen_agent_ports::mobile_access::BindingRegistryPort>,
    pub admission: Arc<dyn zen_agent_ports::mobile_access::ResultAdmissionPort>,
}
#[derive(Clone)]
pub(crate) struct SharedToolExecutor(pub Arc<dyn ToolExecutorPort>);
#[async_trait]
impl ToolExecutorPort for SharedToolExecutor {
    fn cancellation_safety(
        &self,
        r: &ToolExecutionRequest,
    ) -> zen_agent_ports::ExecutionCancellationSafety {
        self.0.cancellation_safety(r)
    }
    async fn execute_tool(&self, r: ToolExecutionRequest) -> anyhow::Result<ToolExecutionResult> {
        self.0.execute_tool(r).await
    }
}
