use anyhow::Result;
use zen_agent_adapters::{LocalPluginExecutableToolExecutor, NativeAndLegacyToolExecutor};
use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState,
    LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, ManagedRuntimeKind, ManagedRuntimeReasonCode,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, SandboxExecResult, SandboxProfile, ToolBackend, ToolPermissionLevel,
    ToolSource,
};
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn legacy_local_plugin_executor_denies_before_host_side_effect() -> Result<()> {
    let workspace = unique_workspace("plugin-m5-denied")?;
    let script_path = workspace.join("bin").join("echo.js");
    std::fs::create_dir_all(script_path.parent().expect("script parent"))?;
    std::fs::write(&script_path, "unused fixture")?;
    let marker = workspace.join("host-child-must-not-run.txt");
    let runtime_path = workspace.join(if cfg!(windows) {
        "denied.cmd"
    } else {
        "denied.sh"
    });
    let body = if cfg!(windows) {
        "echo unexpected>host-child-must-not-run.txt"
    } else {
        "printf unexpected > host-child-must-not-run.txt"
    };
    write_runtime_command(&runtime_path, body)?;
    let executor =
        LocalPluginExecutableToolExecutor::new(vec![runtime_plugin_source(&runtime_path)]);

    let error = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "plugin.runtime.echo.run".to_owned(),
            input_json: "{}".to_owned(),
            context: test_context_with_root(&workspace, SandboxProfile::local_process()),
            backend: Some(ToolBackend::LocalPluginExecutable),
        })
        .await
        .expect_err("legacy plugin executable path must be unavailable");

    assert_eq!(error.to_string(), "sandbox.backend_unavailable");
    assert!(!marker.exists());
    Ok(())
}

#[test]
fn catalog_preflight_accepts_ready_plugin_entrypoint_without_executing() -> Result<()> {
    let workspace = unique_workspace("plugin-preflight-ready")?;
    let script_path = workspace.join("bin").join("echo.js");
    std::fs::create_dir_all(script_path.parent().expect("script parent"))?;
    std::fs::write(&script_path, "unused fixture")?;
    let runtime_path = workspace.join(if cfg!(windows) {
        "ready.cmd"
    } else {
        "ready.sh"
    });
    write_runtime_command(&runtime_path, "echo must-not-run")?;
    let executor =
        LocalPluginExecutableToolExecutor::new(vec![runtime_plugin_source(&runtime_path)]);

    executor.validate_catalog_entrypoint("plugin.runtime.echo.run", &workspace)?;
    Ok(())
}

#[test]
fn catalog_preflight_rejects_plugin_runtime_that_is_not_ready() -> Result<()> {
    let workspace = unique_workspace("plugin-runtime-not-ready")?;
    std::fs::create_dir_all(workspace.join("bin"))?;
    std::fs::write(workspace.join("bin").join("echo.js"), "console.log('ok');")?;

    let mut source = runtime_plugin_source(&workspace.join("missing-runtime"));
    let tool = source.tools.first_mut().expect("plugin tool");
    tool.entrypoint.resolved_runtime_executable_path = None;
    tool.runtime_resolution = Some(RuntimeResolutionEvidence {
        runtime_kind: ManagedRuntimeKind::Node,
        required_version: "22.x".to_owned(),
        resolved_version: None,
        source: RuntimeResolutionSource::Unresolved,
        state: RuntimeResolutionState::SetupNeeded,
        path_label: None,
        cache_key: None,
        checksum_state: None,
        download_source_label: None,
        reason_code: ManagedRuntimeReasonCode::SetupNeeded,
        operator_hint: Some("Run explicit managed runtime bootstrap.".to_owned()),
        side_effects: RuntimeSideEffectMode::None,
    });

    let executor = LocalPluginExecutableToolExecutor::new(vec![source]);
    let err = executor
        .validate_catalog_entrypoint("plugin.runtime.echo.run", &workspace)
        .expect_err("runtime setup-needed should fail catalog preflight");

    assert!(err
        .to_string()
        .contains("runtime-declared local executable runtime is not ready"));
    Ok(())
}

#[test]
fn sandbox_result_maps_to_existing_plugin_output_contract() -> Result<()> {
    let workspace = unique_workspace("plugin-output-contract")?;
    let runtime_path = workspace.join("runtime");
    let executor =
        LocalPluginExecutableToolExecutor::new(vec![runtime_plugin_source(&runtime_path)]);
    let sandbox_output =
        SandboxExecResult::new(7, Vec::new(), b"plugin failed".to_vec(), false, 8192)?;

    let result = executor.map_sandbox_output("plugin.runtime.echo.run", &sandbox_output)?;
    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;

    assert!(result.is_failed());
    assert_eq!(output["contract_kind"], "local_executable_tool_output");
    assert_eq!(output["source_kind"], "plugin.local");
    assert_eq!(output["tool_name"], "plugin.runtime.echo.run");
    assert_eq!(output["stderr"], "plugin failed");
    assert_eq!(output["exit_status"], 7);
    assert_eq!(output["reason_code"], "executable_source.execution.failed");
    Ok(())
}

#[tokio::test]
async fn native_and_legacy_executor_denies_local_plugin_backend() -> Result<()> {
    let workspace = unique_workspace("plugin-composite-route")?;
    let script_path = workspace.join("bin").join("echo.js");
    std::fs::create_dir_all(script_path.parent().expect("script parent"))?;
    std::fs::write(&script_path, "console.log('ok');")?;
    let runtime_path = workspace.join(if cfg!(windows) {
        "runtime.cmd"
    } else {
        "runtime.sh"
    });
    write_runtime_command(&runtime_path, "echo routed plugin runtime ok")?;

    let local_plugin =
        LocalPluginExecutableToolExecutor::new(vec![runtime_plugin_source(&runtime_path)]);
    let executor = NativeAndLegacyToolExecutor::for_p4_m3_with_local_plugin_executor(local_plugin);
    let error = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "plugin.runtime.echo.run".to_owned(),
            input_json: "{}".to_owned(),
            context: test_context_with_root(&workspace, SandboxProfile::local_process()),
            backend: Some(ToolBackend::LocalPluginExecutable),
        })
        .await
        .expect_err("composite legacy plugin route must be unavailable");

    assert_eq!(error.to_string(), "sandbox.backend_unavailable");
    Ok(())
}

fn runtime_plugin_source(runtime_path: &std::path::Path) -> LocalExecutableSourceSnapshot {
    let manifest = LocalExecutableToolManifestSnapshot {
        source_kind: ExecutableSourceKind::PluginLocal,
        source_id: "plugin.runtime.echo".to_owned(),
        source_version: "0.1.0".to_owned(),
        tool_stable_id: "plugin.runtime.echo/run".to_owned(),
        display_name: "Runtime Plugin Echo".to_owned(),
        normalized_tool_name: "plugin.runtime.echo.run".to_owned(),
        source: ToolSource::Plugin,
        entrypoint: LocalExecutableEntrypointRef {
            command: String::new(),
            args: Vec::new(),
            working_dir_ref: Some("plugin_root".to_owned()),
            runtime_kind: Some(ManagedRuntimeKind::Node),
            script_entrypoint: Some("bin/echo.js".to_owned()),
            resolved_runtime_executable_path: Some(runtime_path.to_string_lossy().to_string()),
        },
        input_schema_version: "local_executable.input.v1".to_owned(),
        output_contract_version: "local_executable.output.v1".to_owned(),
        permission_level: ToolPermissionLevel::Execute,
        toolset: "plugin.local".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_hint: true,
        max_result_bytes: Some(8192),
        timeout_ms: 3_000,
        default_compaction_rule: "local_executable_summary".to_owned(),
        concurrency_safe: true,
        required_env_names: Vec::new(),
        required_config_keys: Vec::new(),
        trust_policy_ref: Some("trust.plugin.runtime.echo".to_owned()),
        state: ExecutableSourceState::CatalogVisible,
        reason_code: ExecutableSourceReasonCode::CatalogVisible,
        redaction_marker: "[REDACTED:plugin.runtime.echo]".to_owned(),
        runtime_resolution: Some(RuntimeResolutionEvidence {
            runtime_kind: ManagedRuntimeKind::Node,
            required_version: "22.x".to_owned(),
            resolved_version: Some("v22.11.0".to_owned()),
            source: RuntimeResolutionSource::ManagedCache,
            state: RuntimeResolutionState::Ready,
            path_label: Some("managed-cache:node-v22.11.0".to_owned()),
            cache_key: Some("node-v22.11.0".to_owned()),
            checksum_state: Some("verified".to_owned()),
            download_source_label: None,
            reason_code: ManagedRuntimeReasonCode::RuntimeReady,
            operator_hint: None,
            side_effects: RuntimeSideEffectMode::None,
        }),
    };

    LocalExecutableSourceSnapshot {
        source_kind: ExecutableSourceKind::PluginLocal,
        source_id: "plugin.runtime.echo".to_owned(),
        source_version: "0.1.0".to_owned(),
        display_name: "Runtime plugin".to_owned(),
        enabled: true,
        state: ExecutableSourceState::CatalogVisible,
        reason_code: ExecutableSourceReasonCode::CatalogVisible,
        trust_policy_ref: Some("trust.plugin.runtime.echo".to_owned()),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_count: 1,
        tool_count: 1,
        tools: vec![manifest],
        next_action: None,
    }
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
        authorization_root: workspace_root.to_path_buf(),
        working_directory: workspace_root.to_path_buf(),
        sandbox_profile,
        ..ToolExecutionContext::test_default()
    }
}

#[cfg(windows)]
fn write_runtime_command(path: &std::path::Path, body: &str) -> Result<()> {
    std::fs::write(path, format!("@echo off\r\n{body}\r\n"))?;
    Ok(())
}

#[cfg(not(windows))]
fn write_runtime_command(path: &std::path::Path, body: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n"))?;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions)?;
    Ok(())
}
