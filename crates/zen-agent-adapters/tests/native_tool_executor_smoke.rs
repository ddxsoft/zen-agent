use anyhow::Result;
use zen_agent_adapters::{BuiltinToolOutputCompactor, NativeToolExecutor};
use zen_agent_domain::{SandboxProfile, ToolBackend, ToolOutputCompactionRule};
use zen_agent_ports::{
    ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort, ToolOutputCompactionRequest,
    ToolOutputCompactorPort,
};

#[test]
fn native_shell_classifier_detects_interactive_and_long_running_commands() {
    assert_eq!(
        zen_agent_adapters::classify_shell_command_for_test("vim Cargo.toml").classification,
        "interactive_suspected"
    );
    assert_eq!(
        zen_agent_adapters::classify_shell_command_for_test("tail -f app.log").classification,
        "long_running_suspected"
    );
}

#[test]
fn native_shell_classifier_detects_destructive_and_network_commands() {
    assert_eq!(
        zen_agent_adapters::classify_shell_command_for_test("rm -rf target").classification,
        "destructive_suspected"
    );
    assert_eq!(
        zen_agent_adapters::classify_shell_command_for_test("curl https://example.com")
            .classification,
        "network_suspected"
    );
}

#[test]
fn native_shell_classifier_marks_simple_commands_safe() {
    let classification = zen_agent_adapters::classify_shell_command_for_test("cargo test -q");
    assert_eq!(classification.classification, "safe_non_interactive");
    assert_eq!(
        classification.reason_code,
        "readiness.shell.safe_non_interactive"
    );
}

#[tokio::test]
async fn native_echo_tool_returns_structured_json_output() -> Result<()> {
    let executor = NativeToolExecutor::for_p4_m3();
    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.echo".to_owned(),
            input_json: serde_json::json!({ "text": "hello" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["echoed_text"], "hello");
    assert_eq!(output["tool_mode"], "native");
    Ok(())
}

#[tokio::test]
async fn native_fs_read_reads_workspace_relative_file() -> Result<()> {
    let workspace = unique_workspace("fs-read")?;
    std::fs::write(workspace.join("note.txt"), "hello")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.fs.read".to_owned(),
            input_json: serde_json::json!({ "path": "note.txt" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["path"], "note.txt");
    assert_eq!(output["content"], "hello");
    assert_eq!(output["bytes"], 5);
    assert_eq!(output["truncated"], false);
    Ok(())
}

#[tokio::test]
async fn native_fs_write_writes_workspace_relative_file() -> Result<()> {
    let workspace = unique_workspace("fs-write")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.fs.write".to_owned(),
            input_json: serde_json::json!({
                "path": "note.txt",
                "content": "updated"
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_write()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["path"], "note.txt");
    assert_eq!(output["bytes_written"], 7);
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt"))?,
        "updated"
    );
    Ok(())
}

#[tokio::test]
async fn native_fs_tools_reject_workspace_escape_paths() -> Result<()> {
    let workspace = unique_workspace("fs-boundary")?;
    let read_error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.fs.read".to_owned(),
            input_json: serde_json::json!({ "path": "../outside.txt" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("escape should fail");
    assert!(read_error.to_string().contains("workspace boundary"));

    let outside = workspace
        .parent()
        .expect("temp parent")
        .join(format!("outside-{}.txt", uuid::Uuid::new_v4()));
    let write_error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.fs.write".to_owned(),
            input_json: serde_json::json!({
                "path": outside.to_string_lossy(),
                "content": "nope"
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_write()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("absolute outside path should fail");
    assert!(write_error.to_string().contains("workspace boundary"));
    Ok(())
}

#[tokio::test]
async fn native_fs_read_truncates_large_file() -> Result<()> {
    let workspace = unique_workspace("fs-truncate")?;
    let content = "a".repeat(70_000);
    std::fs::write(workspace.join("large.txt"), content)?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.fs.read".to_owned(),
            input_json: serde_json::json!({ "path": "large.txt" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["bytes"], 70_000);
    assert_eq!(output["truncated"], true);
    assert_eq!(output["content"].as_str().expect("content").len(), 65_536);
    Ok(())
}

#[tokio::test]
async fn native_shell_run_executes_from_workspace_root() -> Result<()> {
    let workspace = unique_workspace("shell-root")?;
    let command = if cfg!(windows) {
        "Get-Location | Select-Object -ExpandProperty Path"
    } else {
        "pwd"
    };

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({ "command": command }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::workspace_shell()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["exit_code"], 0);
    assert!(output["stdout"]
        .as_str()
        .expect("stdout")
        .trim()
        .contains(&workspace.to_string_lossy().to_string()));
    Ok(())
}

#[tokio::test]
async fn native_shell_run_captures_stdout_stderr_and_non_zero_exit() -> Result<()> {
    let workspace = unique_workspace("shell-output")?;
    let command = if cfg!(windows) {
        "[Console]::Out.WriteLine('hello'); [Console]::Error.WriteLine('warn'); exit 7"
    } else {
        "printf 'hello\\n'; printf 'warn\\n' >&2; exit 7"
    };

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({ "command": command }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::workspace_shell()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["exit_code"], 7);
    assert!(output["stdout"].as_str().expect("stdout").contains("hello"));
    assert!(output["stderr"].as_str().expect("stderr").contains("warn"));
    assert_eq!(output["stdout_truncated"], false);
    assert_eq!(output["stderr_truncated"], false);
    Ok(())
}

#[tokio::test]
async fn native_shell_run_times_out_with_bounded_error() -> Result<()> {
    let workspace = unique_workspace("shell-timeout")?;
    let command = if cfg!(windows) {
        "Start-Sleep -Seconds 10"
    } else {
        "sleep 10"
    };

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({ "command": command }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::workspace_shell()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["exit_code"], -1);
    assert_eq!(output["timed_out"], true);
    assert_eq!(output["timeout_secs"], 8);
    assert!(output["elapsed_ms"].as_u64().unwrap() >= 1);
    assert!(output["stdout"].as_str().unwrap().len() <= 65_536);
    assert!(output["stderr"].as_str().unwrap().len() <= 65_536);
    assert_eq!(output["kill_status"], "killed_after_timeout");
    assert_eq!(output["shell_classification"], "long_running_suspected");
    assert_eq!(
        output["shell_reason_code"],
        "readiness.shell.long_running_suspected"
    );
    Ok(())
}

#[tokio::test]
async fn native_shell_run_rejects_missing_shell_capability() -> Result<()> {
    let workspace = unique_workspace("shell-cap")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({ "command": "echo hello" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_write()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("missing shell capability should fail");

    assert!(error.to_string().contains("missing Shell"));
    Ok(())
}

#[tokio::test]
async fn native_shell_run_redacts_provider_and_api_secret_environment() -> Result<()> {
    unsafe {
        std::env::set_var("OPENAI_API_KEY", "should-not-leak");
        std::env::set_var("ZEN_AGENT_TEST_TOKEN", "should-not-leak");
        std::env::set_var("ZEN_AGENT_TEST_SAFE_VALUE", "visible");
    }
    let workspace = unique_workspace("shell-redaction")?;
    let command = if cfg!(windows) {
        "[Console]::Out.WriteLine($env:OPENAI_API_KEY); [Console]::Out.WriteLine($env:ZEN_AGENT_TEST_TOKEN); [Console]::Out.WriteLine($env:ZEN_AGENT_TEST_SAFE_VALUE)"
    } else {
        "printf '%s\\n' \"$OPENAI_API_KEY\" \"$ZEN_AGENT_TEST_TOKEN\" \"$ZEN_AGENT_TEST_SAFE_VALUE\""
    };

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({ "command": command }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::workspace_shell()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    let stdout = output["stdout"].as_str().expect("stdout");
    assert!(!stdout.contains("should-not-leak"));
    assert!(stdout.contains("visible"));
    assert!(output["redacted_env_count"].as_u64().unwrap_or(0) >= 2);

    unsafe {
        std::env::remove_var("OPENAI_API_KEY");
        std::env::remove_var("ZEN_AGENT_TEST_TOKEN");
        std::env::remove_var("ZEN_AGENT_TEST_SAFE_VALUE");
    }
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

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_verbose_shell_output() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor::default();
    let result = compactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "default".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_call_id: "tool-call-1".to_owned(),
            tool_name: "native.shell.run".to_owned(),
            original_output_json: serde_json::json!({
                "exit_code": 0,
                "stdout": "line\n".repeat(500),
                "stderr": "",
                "stdout_truncated": false,
                "stderr_truncated": false
            })
            .to_string(),
        })
        .await?;

    assert!(result.compacted_output_json.len() < result.evidence.original_byte_count);
    assert_eq!(
        result.evidence.rule,
        ToolOutputCompactionRule::ShellOutputHeadTail
    );
    Ok(())
}

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_filesystem_grep_output() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor::default();
    let output = serde_json::json!({
        "path": ".",
        "normalized_path": ".",
        "query": "needle",
        "include": "*.rs",
        "matches": (0..50)
            .map(|index| {
                serde_json::json!({
                    "path": "main.rs",
                    "line_number": index + 1,
                    "line": format!("needle line {index}"),
                    "before": [],
                    "after": []
                })
            })
            .collect::<Vec<_>>(),
        "ignored_directories": ["target"],
        "searched_file_count": 1,
        "skipped_binary_count": 0,
        "skipped_large_file_count": 0,
        "original_count": 50,
        "returned_count": 50,
        "original_bytes": 12000,
        "returned_bytes": 8000,
        "max_result_bytes": 65536,
        "truncated": false,
        "truncation_reason": "none",
        "summary_rule": "filesystem_grep_summary",
        "limit": 200,
        "max_file_bytes": 65536
    });

    let result = compactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "default".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_call_id: "tool-call-1".to_owned(),
            tool_name: "native.fs.grep".to_owned(),
            original_output_json: output.to_string(),
        })
        .await?;

    let compacted: serde_json::Value = serde_json::from_str(&result.compacted_output_json)?;
    assert_eq!(
        result.evidence.rule,
        ToolOutputCompactionRule::JsonFieldPrune
    );
    assert_eq!(compacted["summary_kind"], "filesystem_grep_summary");
    assert_eq!(compacted["original_count"], 50);
    assert!(compacted["sample_matches"].as_array().unwrap().len() <= 5);
    assert!(result.compacted_output_json.len() < result.evidence.original_byte_count);
    Ok(())
}

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_filesystem_list_output() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor::default();
    let output = serde_json::json!({
        "path": ".",
        "normalized_path": ".",
        "entries": (0..20)
            .map(|index| serde_json::json!({
                "path": format!("file-{index}.txt"),
                "kind": "file"
            }))
            .collect::<Vec<_>>(),
        "ignored_directories": [".git"],
        "original_count": 20,
        "returned_count": 20,
        "original_bytes": 3000,
        "returned_bytes": 2000,
        "max_result_bytes": 65536,
        "truncated": false,
        "truncation_reason": "none",
        "summary_rule": "filesystem_listing_summary",
        "limit": 200
    });

    let result = compactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "default".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_call_id: "tool-call-2".to_owned(),
            tool_name: "native.fs.list".to_owned(),
            original_output_json: output.to_string(),
        })
        .await?;

    let compacted: serde_json::Value = serde_json::from_str(&result.compacted_output_json)?;
    assert_eq!(
        result.evidence.rule,
        ToolOutputCompactionRule::JsonFieldPrune
    );
    assert_eq!(compacted["summary_kind"], "filesystem_listing_summary");
    assert_eq!(compacted["original_count"], 20);
    assert!(compacted["sample_entries"].as_array().unwrap().len() <= 5);
    Ok(())
}

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_filesystem_glob_output() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor::default();
    let output = serde_json::json!({
        "path": ".",
        "normalized_path": ".",
        "pattern": "*.rs",
        "matches": (0..20)
            .map(|index| serde_json::json!({
                "path": format!("file-{index}.rs"),
                "kind": "file"
            }))
            .collect::<Vec<_>>(),
        "ignored_directories": ["target"],
        "original_count": 20,
        "returned_count": 20,
        "original_bytes": 3000,
        "returned_bytes": 2000,
        "max_result_bytes": 65536,
        "truncated": false,
        "truncation_reason": "none",
        "summary_rule": "filesystem_glob_summary",
        "limit": 200
    });

    let result = compactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "default".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_call_id: "tool-call-3".to_owned(),
            tool_name: "native.fs.glob".to_owned(),
            original_output_json: output.to_string(),
        })
        .await?;

    let compacted: serde_json::Value = serde_json::from_str(&result.compacted_output_json)?;
    assert_eq!(
        result.evidence.rule,
        ToolOutputCompactionRule::JsonFieldPrune
    );
    assert_eq!(compacted["summary_kind"], "filesystem_glob_summary");
    assert_eq!(compacted["original_count"], 20);
    assert!(compacted["sample_matches"].as_array().unwrap().len() <= 5);
    Ok(())
}
