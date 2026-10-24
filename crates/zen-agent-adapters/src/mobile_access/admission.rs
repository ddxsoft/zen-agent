//! Complete authoritative MCP result admission shared by direct and Agent calls.
use super::bindings::TrustedBindingRegistry;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc};
use zen_agent_domain::mobile_access::{
    parse_json_strict, AccessError, AccessResult, ExpectedValue, ToolBinding, VerifiedToolResult,
};
use zen_agent_ports::{
    mobile_access::{BindingRegistryPort, ResultAdmissionPort},
    ExecutionCancellationSafety, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort,
};
fn invalid() -> AccessError {
    AccessError::invalid_result()
}
fn require(test: bool) -> AccessResult<()> {
    if test {
        Ok(())
    } else {
        Err(invalid())
    }
}
#[derive(Clone)]
pub struct McpResultAdmission {
    registry: Arc<TrustedBindingRegistry>,
}
impl McpResultAdmission {
    pub fn new(registry: Arc<TrustedBindingRegistry>) -> Self {
        Self { registry }
    }
    fn known(&self, b: &ToolBinding) -> AccessResult<()> {
        require(self.registry.get(&b.id)?.as_ref() == Some(b))
    }
}
impl ResultAdmissionPort for McpResultAdmission {
    fn validate_input(&self, b: &ToolBinding, args: &Value) -> AccessResult<()> {
        self.known(b)?;
        if self.registry.input_validator(&b.id)?.is_valid(args) {
            Ok(())
        } else {
            Err(AccessError::invalid_input())
        }
    }
    fn admit(
        &self,
        b: &ToolBinding,
        args: &Value,
        executed: &ToolExecutionResult,
    ) -> AccessResult<VerifiedToolResult> {
        self.known(b)?;
        require(self.registry.input_validator(&b.id)?.is_valid(args))?;
        require(executed.output_json.len() <= b.max_executor_bytes)?;
        let outer = parse_json_strict(&executed.output_json).map_err(|_| invalid())?;
        require(
            outer["contract_kind"] == "mcp_tool_output"
                && outer["backend"] == "mcp"
                && outer["transport"] == "http"
                && outer["server_id"] == b.server_id
                && outer["raw_tool_name"] == b.raw_tool_name
                && outer["normalized_tool_name"] == b.normalized_tool_name()
                && outer["truncated"] == false,
        )?;
        let raw = outer["output_json"].as_str().ok_or_else(invalid)?;
        require(
            raw.len() <= b.max_mcp_result_bytes
                && outer["original_bytes"].as_u64() == Some(raw.len() as u64)
                && outer["returned_bytes"].as_u64() == Some(raw.len() as u64),
        )?;
        let mcp = parse_json_strict(raw).map_err(|_| invalid())?;
        let is_error = mcp["isError"].as_bool().ok_or_else(invalid)?;
        let payload = mcp
            .get("structuredContent")
            .filter(|p| p.is_object())
            .ok_or_else(invalid)?;
        let content = mcp["content"].as_array().ok_or_else(invalid)?;
        require(content.len() == 1 && content[0]["type"] == "text")?;
        let text = content[0]["text"].as_str().ok_or_else(invalid)?;
        require(parse_json_strict(text).map_err(|_| invalid())? == *payload)?;
        require(self.registry.output_validator(&b.id)?.is_valid(payload))?;
        require(is_error == executed.is_failed() && is_error == payload.get("error").is_some())?;
        let request_id = args.pointer(&b.request_id_pointer).ok_or_else(invalid)?;
        if is_error {
            let error = &payload["error"];
            require(error.get("request_id") == Some(request_id))?;
            return Err(AccessError::remote(
                error["code"].as_str().ok_or_else(invalid)?,
                error["retryable"].as_bool().ok_or_else(invalid)?,
            )?);
        }
        if let Some(actual) = payload.get("request_id") {
            require(actual == request_id)?;
        }
        for rule in &b.version_assertions {
            let expected = match &rule.expected {
                ExpectedValue::Literal { value } => Some(value),
                ExpectedValue::ArgumentPointer { pointer } => args.pointer(pointer),
            };
            require(expected.is_some() && payload.pointer(&rule.output_pointer) == expected)?;
        }
        Ok(VerifiedToolResult {
            payload: payload.clone(),
            schema_digest: b.output_schema.sha256.clone(),
            binding_revision: b.revision.clone(),
            mcp_bytes: raw.len(),
            executor_bytes: executed.output_json.len(),
        })
    }
}
#[derive(Clone)]
pub struct AdmittingMcpExecutor {
    gate: Arc<super::execution::ToolExecutionGate>,
    inner: Arc<dyn ToolExecutorPort>,
    bindings: Arc<BTreeMap<String, ToolBinding>>,
    admission: Arc<dyn ResultAdmissionPort>,
}
impl AdmittingMcpExecutor {
    pub fn new(
        inner: Arc<dyn ToolExecutorPort>,
        registry: Arc<dyn BindingRegistryPort>,
        admission: Arc<dyn ResultAdmissionPort>,
    ) -> AccessResult<Self> {
        let mut bindings = BTreeMap::new();
        for b in registry.list()? {
            if bindings.insert(b.normalized_tool_name(), b).is_some() {
                return Err(AccessError::new("ambiguous_tool_binding", 503, false));
            }
        }
        Ok(Self {
            gate: Arc::new(super::execution::ToolExecutionGate::default()),
            inner,
            bindings: Arc::new(bindings),
            admission,
        })
    }
    pub fn with_execution_gate(mut self, gate: Arc<super::execution::ToolExecutionGate>) -> Self {
        self.gate = gate;
        self
    }
    async fn execute_admitted(
        &self,
        r: ToolExecutionRequest,
    ) -> anyhow::Result<ToolExecutionResult> {
        let Some(binding) = self.bindings.get(&r.tool_name) else {
            return self.inner.execute_tool(r).await;
        };
        let args = match parse_json_strict(&r.input_json) {
            Ok(v) => v,
            Err(e) => return Ok(Self::failure(e)),
        };
        if let Err(e) = self.admission.validate_input(binding, &args) {
            return Ok(Self::failure(e));
        }
        let result = self.inner.execute_tool(r).await?;
        match self.admission.admit(binding, &args, &result) {
            Ok(_) => Ok(result),
            Err(e) if result.is_failed() && e.status != 502 => Ok(result),
            Err(e) => Ok(Self::failure(e)),
        }
    }
    fn failure(error: AccessError) -> ToolExecutionResult {
        ToolExecutionResult::failed_with_evidence("authoritative tool result rejected",json!({"contract_kind":"mcp_admission_failure","error":{"code":error.code,"retryable":error.retryable}}).to_string())
    }
}
#[async_trait]
impl ToolExecutorPort for AdmittingMcpExecutor {
    fn cancellation_safety(&self, r: &ToolExecutionRequest) -> ExecutionCancellationSafety {
        self.inner.cancellation_safety(r)
    }
    async fn execute_tool(&self, r: ToolExecutionRequest) -> anyhow::Result<ToolExecutionResult> {
        if !self.bindings.contains_key(&r.tool_name) {
            return self.inner.execute_tool(r).await;
        }
        let this = self.clone();
        self.gate
            .run_for_task(r.context.task_id.clone(), async move {
                this.execute_admitted(r).await
            })
            .await
    }
}
