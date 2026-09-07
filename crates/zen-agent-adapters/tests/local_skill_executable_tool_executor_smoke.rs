use anyhow::Result;
use zen_agent_adapters::LocalSkillExecutableToolExecutor;
use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState,
    LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, ManagedRuntimeKind, ManagedRuntimeReasonCode,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, SandboxProfile, ToolBackend, ToolPermissionLevel, ToolSource,
};
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn output_capture_drains_both_large_streams_and_preserves_exit_status() -> Result<()> {
    for exit_code in [0, 7] {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        std::fs::create_dir_all(root.join("bin"))?;
        std::fs::write(root.join("bin/echo.js"), "unused fixture")?;
        let stdout = vec![b'o'; 256 * 1024];
        let stderr = vec![b'e'; 256 * 1024];
        std::fs::write(root.join("stdout.txt"), &stdout)?;
        std::fs::write(root.join("stderr.txt"), &stderr)?;
        let runtime_path = root.join(if cfg!(windows) {
            "output.cmd"
        } else {
            "output.sh"
        });
        let body = if cfg!(windows) {
            format!("type stderr.txt 1>&2\r\ntype stdout.txt\r\nexit /b {exit_code}")
        } else {
            format!("cat stderr.txt >&2\ncat stdout.txt\nexit {exit_code}")
        };
        write_runtime_command(&runtime_path, &body)?;
        let executor =
            LocalSkillExecutableToolExecutor::new(vec![runtime_skill_source(&runtime_path)]);
        let result = executor
            .execute_tool(ToolExecutionRequest {
                tool_name: "skill.runtime.echo".to_owned(),
                input_json: "{}".to_owned(),
                context: test_context_with_root(root, SandboxProfile::local_process()),
                backend: Some(ToolBackend::LocalSkillExecutable),
            })
            .await?;
        let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
        assert_eq!(result.is_failed(), exit_code != 0);
        assert_eq!(output["exit_status"], exit_code);
        assert_eq!(output["original_bytes"], stdout.len() + stderr.len());
        assert_eq!(output["returned_bytes"], 8192);
        assert_eq!(output["stdout"], "o".repeat(8192));
        assert_eq!(output["stderr"], "");
        assert_eq!(output["truncated"], true);
        assert_eq!(
            output["reason_code"],
            if exit_code == 0 {
                "executable_source.output.truncated"
            } else {
                "executable_source.execution.failed"
            }
        );
    }
    Ok(())
}

#[tokio::test]
async fn output_capture_timeout_still_bounds_a_continuous_writer() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    std::fs::create_dir_all(root.join("bin"))?;
    std::fs::write(root.join("bin/echo.js"), "unused fixture")?;
    let runtime_path = root.join(if cfg!(windows) {
        "output.cmd"
    } else {
        "output.sh"
    });
    write_runtime_command(
        &runtime_path,
        if cfg!(windows) {
            ":loop\r\necho output\r\ngoto loop"
        } else {
            "while :; do printf output; done"
        },
    )?;
    let mut source = runtime_skill_source(&runtime_path);
    source.tools[0].timeout_ms = 100;
    let executor = LocalSkillExecutableToolExecutor::new(vec![source]);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        executor.execute_tool(ToolExecutionRequest {
            tool_name: "skill.runtime.echo".to_owned(),
            input_json: "{}".to_owned(),
            context: test_context_with_root(root, SandboxProfile::local_process()),
            backend: Some(ToolBackend::LocalSkillExecutable),
        }),
    )
    .await??;
    assert!(result.is_failed());
    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["failure_chain"], "local executable timed out");
    Ok(())
}

#[tokio::test]
async fn runtime_declared_skill_tool_executes_through_resolved_interpreter_without_path_leakage(
) -> Result<()> {
    let workspace = unique_workspace("skill-runtime-exec")?;
    let script_path = workspace.join("bin").join("echo.js");
    std::fs::create_dir_all(script_path.parent().expect("script parent"))?;
    std::fs::write(
        &script_path,
        "console.log('script body should not run directly');",
    )?;

    let runtime_name = if cfg!(windows) {
        "runtime.cmd"
    } else {
        "runtime.sh"
    };
    let runtime_path = workspace.join(runtime_name);
    write_runtime_command(&runtime_path, "echo runtime interpreter ok")?;

    let executor = LocalSkillExecutableToolExecutor::new(vec![runtime_skill_source(&runtime_path)]);
    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "skill.runtime.echo".to_owned(),
            input_json: "{}".to_owned(),
            context: test_context_with_root(&workspace, SandboxProfile::local_process()),
            backend: Some(ToolBackend::LocalSkillExecutable),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert!(!result.is_failed());
    assert_eq!(output["contract_kind"], "local_executable_tool_output");
    assert_eq!(
        output["reason_code"],
        "executable_source.execution.succeeded"
    );
    assert!(output["stdout"]
        .as_str()
        .unwrap_or_default()
        .contains("runtime interpreter ok"));
    assert_eq!(output["runtime_kind"], "node");
    assert_eq!(output["runtime_source"], "managed_cache");
    assert_eq!(output["runtime_version"], "v22.11.0");
    assert_eq!(output["runtime_path_label"], "managed-cache:node-v22.11.0");
    assert!(!result
        .output_json
        .contains(&runtime_path.to_string_lossy().to_string()));
    assert!(!result
        .output_json
        .contains(&script_path.to_string_lossy().to_string()));
    Ok(())
}

#[tokio::test]
async fn workspace_binding_local_skill_process_uses_working_directory() -> Result<()> {
    let root = unique_workspace("skill-cwd")?;
    let cwd = root.join("nested");
    std::fs::create_dir_all(&cwd)?;
    std::fs::create_dir_all(root.join("bin"))?;
    std::fs::write(root.join("bin").join("echo.js"), "console.log('ok');")?;
    let runtime_path = root.join(if cfg!(windows) { "cwd.cmd" } else { "cwd.sh" });
    write_runtime_command(
        &runtime_path,
        if cfg!(windows) { "echo %CD%" } else { "pwd" },
    )?;
    let executor = LocalSkillExecutableToolExecutor::new(vec![runtime_skill_source(&runtime_path)]);
    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "skill.runtime.echo".to_owned(),
            input_json: "{}".to_owned(),
            context: test_context_with_binding(&root, &cwd, SandboxProfile::local_process()),
            backend: Some(ToolBackend::LocalSkillExecutable),
        })
        .await?;
    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert!(output["stdout"]
        .as_str()
        .unwrap()
        .contains(&cwd.to_string_lossy().to_string()));
    Ok(())
}

fn runtime_skill_source(runtime_path: &std::path::Path) -> LocalExecutableSourceSnapshot {
    let manifest = LocalExecutableToolManifestSnapshot {
        source_kind: ExecutableSourceKind::SkillPackageLocal,
        source_id: "skill.runtime".to_owned(),
        source_version: "1.0.0".to_owned(),
        tool_stable_id: "echo".to_owned(),
        display_name: "Runtime Echo".to_owned(),
        normalized_tool_name: "skill.runtime.echo".to_owned(),
        source: ToolSource::SkillPackage,
        entrypoint: LocalExecutableEntrypointRef {
            command: String::new(),
            args: Vec::new(),
            working_dir_ref: Some("package_root".to_owned()),
            runtime_kind: Some(ManagedRuntimeKind::Node),
            script_entrypoint: Some("bin/echo.js".to_owned()),
            resolved_runtime_executable_path: Some(runtime_path.to_string_lossy().to_string()),
        },
        input_schema_version: "local_executable.input.v1".to_owned(),
        output_contract_version: "local_executable.output.v1".to_owned(),
        permission_level: ToolPermissionLevel::Execute,
        toolset: "skill.local".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_hint: true,
        max_result_bytes: Some(8192),
        timeout_ms: 3_000,
        default_compaction_rule: "local_executable_summary".to_owned(),
        concurrency_safe: true,
        required_env_names: Vec::new(),
        required_config_keys: Vec::new(),
        trust_policy_ref: Some("trust.skill.runtime".to_owned()),
        state: ExecutableSourceState::CatalogVisible,
        reason_code: ExecutableSourceReasonCode::CatalogVisible,
        redaction_marker: "[REDACTED:skill.runtime]".to_owned(),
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
        source_kind: ExecutableSourceKind::SkillPackageLocal,
        source_id: "skill.runtime".to_owned(),
        source_version: "1.0.0".to_owned(),
        display_name: "Runtime skill".to_owned(),
        enabled: true,
        state: ExecutableSourceState::CatalogVisible,
        reason_code: ExecutableSourceReasonCode::CatalogVisible,
        trust_policy_ref: Some("trust.skill.runtime".to_owned()),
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

fn test_context_with_binding(
    authorization_root: &std::path::Path,
    working_directory: &std::path::Path,
    sandbox_profile: SandboxProfile,
) -> ToolExecutionContext {
    ToolExecutionContext {
        authorization_root: authorization_root.to_path_buf(),
        working_directory: working_directory.to_path_buf(),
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
