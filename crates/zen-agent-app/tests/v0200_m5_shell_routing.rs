use std::path::PathBuf;

use anyhow::Result;
use zen_agent_adapters::NativeToolExecutor;
use zen_agent_domain::{SandboxProfile, ToolBackend};
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn legacy_native_shell_executor_is_fail_closed_without_host_side_effect() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let marker = directory.path().join("host-child-must-not-run.txt");
    let command = if cfg!(windows) {
        format!(
            "Set-Content -LiteralPath '{}' -Value unexpected",
            marker.to_string_lossy().replace('\'', "''")
        )
    } else {
        format!("printf unexpected > '{}'", marker.to_string_lossy())
    };

    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({"command": command}).to_string(),
            context: ToolExecutionContext {
                workspace_id: "m5-shell".to_owned(),
                session_id: "m5-session".to_owned(),
                task_id: "m5-task".to_owned(),
                authorization_root: directory.path().to_path_buf(),
                working_directory: directory.path().to_path_buf(),
                sandbox_profile: SandboxProfile::workspace_shell(),
            },
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("legacy shell executor must be unavailable after M5 routing");

    assert_eq!(error.to_string(), "sandbox.backend_unavailable");
    assert!(!marker.exists());
    Ok(())
}

#[test]
fn native_shell_product_source_contains_no_host_process_constructor() {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let source = std::fs::read_to_string(
        workspace.join("zen-agent-adapters/src/tools/native_tool_executor.rs"),
    )
    .expect("native executor source");

    assert!(!source.contains("tokio::process::Command::new"));
    assert!(!source.contains("child.wait_with_output()"));
}

#[test]
fn tool_service_keeps_untyped_shell_calls_at_the_m6_admission_boundary() {
    let source = include_str!("../src/app/services/tool/container_dispatcher/mod.rs");
    let process = include_str!("../src/app/services/tool/container_dispatcher/process/continuation.rs");
    let boundary = source
        .find("tool_call.tool_name == \"native.shell.run\"")
        .expect("typed shell authority boundary");
    let typed = source
        .find("execute_scoped_process_continuation")
        .expect("M6 typed continuation route");
    assert!(typed < boundary);
    // The shell continuation now routes through the owned streaming execution,
    // which still dispatches only through the typed bridge raw one-shot method.
    assert!(process.contains("execute_shell_one_shot_continuation("));
    assert!(process.contains("execute_shell_one_shot_raw(request)"));
    assert!(!process.contains("self.deps.executor.execute_tool"));
    let legacy_call = source[boundary..]
        .find("self.deps.executor.execute_tool(request)")
        .expect("non-process legacy executor call");
    let denial = source[boundary..]
        .find("approval.execution_admission_denied")
        .expect("untyped process denial");

    assert!(denial < legacy_call);
}
