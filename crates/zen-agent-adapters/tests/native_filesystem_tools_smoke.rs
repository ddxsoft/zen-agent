use anyhow::Result;
use zen_agent_adapters::NativeToolExecutor;
use zen_agent_domain::{SandboxProfile, ToolBackend};
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn native_fs_list_rejects_missing_filesystem_read_capability() -> Result<()> {
    let workspace = unique_workspace("fs-list-cap")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.fs.list".to_owned(),
            input_json: serde_json::json!({ "path": "." }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::no_external_access()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("missing read capability should fail");

    assert!(error.to_string().contains("missing FilesystemRead"));
    Ok(())
}

#[tokio::test]
async fn native_fs_list_rejects_workspace_escape_paths() -> Result<()> {
    let workspace = unique_workspace("fs-list-boundary")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.fs.list".to_owned(),
            input_json: serde_json::json!({ "path": "../outside" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("escape should fail");

    assert!(error.to_string().contains("workspace boundary"));
    Ok(())
}

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

fn test_context_with_root(
    workspace_root: &std::path::Path,
    sandbox_profile: SandboxProfile,
) -> ToolExecutionContext {
    ToolExecutionContext {
        workspace_root: workspace_root.to_path_buf(),
        sandbox_profile,
        ..ToolExecutionContext::test_default()
    }
}
