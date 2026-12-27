use anyhow::Result;
use serde_json::Value;
use std::path::Path;
use zen_agent_adapters::NativeToolExecutor;
use zen_agent_domain::{SandboxProfile, ToolBackend};
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

pub async fn call(root: &Path, name: &str, input: Value) -> Result<Value> {
    call_in_directory(root, root, name, input).await
}

pub async fn call_in_directory(root: &Path, cwd: &Path, name: &str, input: Value) -> Result<Value> {
    let output = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: name.to_owned(),
            input_json: input.to_string(),
            context: ToolExecutionContext {
                authorization_root: root.to_path_buf(),
                working_directory: cwd.to_path_buf(),
                sandbox_profile: SandboxProfile::filesystem_write(),
                ..ToolExecutionContext::test_default()
            },
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;
    Ok(serde_json::from_str(&output.output_json)?)
}
