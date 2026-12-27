use anyhow::Result;
use zen_agent_adapters::{BuiltinToolOutputCompactor, NativeToolExecutor};
use zen_agent_domain::{SandboxProfile, ToolBackend, ToolOutputCompactionRule};
use zen_agent_ports::{
    ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort, ToolOutputCompactionRequest,
    ToolOutputCompactorPort,
};

#[tokio::test]
async fn retrieval_compaction_preserves_complete_bounded_json_even_with_small_context_budget(
) -> Result<()> {
    for tool_name in [
        "native.web.search",
        "native.web.fetch",
        "knowledge.search",
        "knowledge.fetch",
    ] {
        let original = serde_json::json!({"state":"partial","content":"中文正文".repeat(2000),"citation":{"reference":{"content_digest":"original-full-source"}},"reference_id":"issued-reference","next_cursor":"issued-cursor","returned_bytes":24000,"truncated":true,"expires_at":"2026-10-10T10:00:00Z","usage":{"budget_charged_credits":0,"provider_reported_credits":null},"diagnostics":{"reason_code":"output_limit"}}).to_string();
        let mut policy = zen_agent_domain::ContextReductionPolicy::default();
        policy.new_reduction_stages_enabled = true;
        policy.tool_result_budget_bytes = 1024;
        let result = BuiltinToolOutputCompactor
            .compact_tool_output(ToolOutputCompactionRequest {
                workspace_id: "fixture".into(),
                session_id: "fixture".into(),
                task_id: "fixture".into(),
                tool_call_id: "fixture".into(),
                tool_name: tool_name.into(),
                original_output_json: original.clone(),
                reduction_policy: policy,
            })
            .await?;
        assert_eq!(
            result.compacted_output_json, original,
            "preserve body/cursor/usage together for {tool_name}"
        );
        assert_eq!(result.evidence.rule, ToolOutputCompactionRule::None);
    }
    Ok(())
}

#[tokio::test]
async fn retrieval_compaction_rejects_invalid_or_unbounded_json() {
    for original in [
        "not JSON".into(),
        serde_json::json!({"content":"x".repeat(65536)}).to_string(),
    ] {
        let result = BuiltinToolOutputCompactor
            .compact_tool_output(ToolOutputCompactionRequest {
                workspace_id: "fixture".into(),
                session_id: "fixture".into(),
                task_id: "fixture".into(),
                tool_call_id: "fixture".into(),
                tool_name: "native.web.fetch".into(),
                original_output_json: original,
                reduction_policy: Default::default(),
            })
            .await;
        assert!(
            result.is_err(),
            "invalid result must never enter the model context"
        );
    }
}

#[tokio::test]
async fn retrieval_tools_require_session_runtime_instead_of_native_fallback() -> Result<()> {
    for name in [
        "native.web.search",
        "native.web.fetch",
        "knowledge.search",
        "knowledge.fetch",
        "native.history.search",
        "native.history.read",
        "knowledge.feedback",
        "knowledge.usage_report",
    ] {
        let result = NativeToolExecutor::for_p4_m3()
            .execute_tool(ToolExecutionRequest {
                max_result_bytes: None,
                tool_name: name.into(),
                input_json: "{}".into(),
                context: ToolExecutionContext::test_default(),
                backend: Some(ToolBackend::NativeBuiltin),
            })
            .await
            .expect("typed failed result");
        assert!(result.is_failed());
        let v: serde_json::Value = serde_json::from_str(&result.output_json)?;
        assert_eq!(v["reason_code"], "retrieval.runtime_required");
        assert_eq!(v["dispatched"], false);
    }
    Ok(())
}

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
            max_result_bytes: None,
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
            max_result_bytes: None,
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
async fn workspace_binding_native_fs_read_uses_working_directory_and_authorization_root(
) -> Result<()> {
    let authorization_root = unique_workspace("fs-read-working-directory")?;
    let working_directory = authorization_root.join("project-a");
    let sibling = authorization_root.join("project-b");
    std::fs::create_dir_all(&working_directory)?;
    std::fs::create_dir_all(&sibling)?;
    std::fs::write(working_directory.join("note.txt"), "project-a")?;
    std::fs::write(sibling.join("sibling.txt"), "project-b")?;

    let executor = NativeToolExecutor::for_p4_m3();
    let relative = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.read".to_owned(),
            input_json: serde_json::json!({ "path": "note.txt" }).to_string(),
            context: test_context_with_binding(
                &authorization_root,
                &working_directory,
                SandboxProfile::filesystem_read(),
            ),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;
    let relative: serde_json::Value = serde_json::from_str(&relative.output_json)?;
    assert_eq!(relative["content"], "project-a");

    let sibling = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.read".to_owned(),
            input_json: serde_json::json!({ "path": "../project-b/sibling.txt" }).to_string(),
            context: test_context_with_binding(
                &authorization_root,
                &working_directory,
                SandboxProfile::filesystem_read(),
            ),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;
    let sibling: serde_json::Value = serde_json::from_str(&sibling.output_json)?;
    assert_eq!(sibling["content"], "project-b");
    Ok(())
}

#[tokio::test]
async fn native_fs_write_writes_workspace_relative_file() -> Result<()> {
    let workspace = unique_workspace("fs-write")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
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
async fn native_fs_edit_replaces_exact_text_and_returns_mutation_outcome() -> Result<()> {
    let workspace = unique_workspace("fs-edit")?;
    std::fs::write(workspace.join("note.txt"), "hello world")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.edit".to_owned(),
            input_json: serde_json::json!({
                "path": "note.txt",
                "old_text": "world",
                "new_text": "agent"
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_write()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "coder_mutation_outcome");
    assert_eq!(output["tool_name"], "native.fs.edit");
    assert_eq!(output["status"], "applied");
    assert_eq!(output["reason_code"], "coder.fs.apply.succeeded");
    assert_eq!(output["changed_files"][0]["path"], "note.txt");
    assert!(output["changed_files"][0]["before_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert!(output["changed_files"][0]["after_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert!(output["rollback_hint"].is_object());
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt"))?,
        "hello agent"
    );
    Ok(())
}

#[tokio::test]
async fn native_fs_edit_reports_missing_old_text_without_writing() -> Result<()> {
    let workspace = unique_workspace("fs-edit-missing")?;
    let file = workspace.join("note.txt");
    std::fs::write(&file, "hello world")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.edit".to_owned(),
            input_json: serde_json::json!({
                "path": "note.txt",
                "old_text": "absent",
                "new_text": "agent"
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_write()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "coder_mutation_outcome");
    assert_eq!(output["status"], "failed");
    assert_eq!(output["reason_code"], "coder.fs.edit.old_text_not_found");
    assert_eq!(std::fs::read_to_string(file)?, "hello world");
    Ok(())
}

#[tokio::test]
async fn native_fs_edit_rejects_missing_filesystem_write_capability() -> Result<()> {
    let workspace = unique_workspace("fs-edit-cap")?;
    std::fs::write(workspace.join("note.txt"), "hello world")?;

    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.edit".to_owned(),
            input_json: serde_json::json!({
                "path": "note.txt",
                "old_text": "world",
                "new_text": "agent"
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("missing write capability should fail");

    assert!(error.to_string().contains("missing FilesystemWrite"));
    Ok(())
}

#[tokio::test]
async fn native_fs_patch_applies_strict_patch_and_returns_mutation_outcome() -> Result<()> {
    let workspace = unique_workspace("fs-patch")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "old\n")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.patch".to_owned(),
            input_json: serde_json::json!({
                "patch": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n",
                "expected_files": ["src/lib.rs"],
                "apply_mode": "strict"
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_write()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "coder_mutation_outcome");
    assert_eq!(output["tool_name"], "native.fs.patch");
    assert_eq!(output["status"], "applied");
    assert_eq!(output["reason_code"], "coder.fs.apply.succeeded");
    assert_eq!(output["changed_files"][0]["path"], "src/lib.rs");
    assert_eq!(std::fs::read_to_string(&file)?, "new\n");
    Ok(())
}

#[tokio::test]
async fn workspace_binding_native_fs_edit_and_patch_use_working_directory() -> Result<()> {
    let authorization_root = unique_workspace("coder-working-directory")?;
    let working_directory = authorization_root.join("project-a");
    let file = working_directory.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().expect("source parent"))?;
    std::fs::write(&file, "hello old\n")?;
    let executor = NativeToolExecutor::for_p4_m3();

    let edit = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.edit".to_owned(),
            input_json: serde_json::json!({
                "path": "src/lib.rs",
                "old_text": "hello",
                "new_text": "welcome"
            })
            .to_string(),
            context: test_context_with_binding(
                &authorization_root,
                &working_directory,
                SandboxProfile::filesystem_write(),
            ),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;
    let edit: serde_json::Value = serde_json::from_str(&edit.output_json)?;
    assert_eq!(edit["status"], "applied");

    let patch = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.patch".to_owned(),
            input_json: serde_json::json!({
                "patch": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-welcome old\n+welcome new\n",
                "expected_files": ["src/lib.rs"],
                "apply_mode": "strict"
            })
            .to_string(),
            context: test_context_with_binding(
                &authorization_root,
                &working_directory,
                SandboxProfile::filesystem_write(),
            ),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;
    let patch: serde_json::Value = serde_json::from_str(&patch.output_json)?;
    assert_eq!(patch["status"], "applied");
    assert_eq!(std::fs::read_to_string(file)?, "welcome new\n");
    Ok(())
}

#[tokio::test]
async fn native_fs_patch_reports_context_mismatch_without_writing() -> Result<()> {
    let workspace = unique_workspace("fs-patch-mismatch")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "actual\n")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.patch".to_owned(),
            input_json: serde_json::json!({
                "patch": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n",
                "expected_files": ["src/lib.rs"],
                "apply_mode": "strict"
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_write()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "coder_mutation_outcome");
    assert_eq!(output["status"], "failed");
    assert_eq!(output["reason_code"], "coder.fs.patch.context_mismatch");
    assert_eq!(std::fs::read_to_string(&file)?, "actual\n");
    Ok(())
}

#[tokio::test]
async fn native_fs_patch_rejects_missing_filesystem_write_capability() -> Result<()> {
    let workspace = unique_workspace("fs-patch-cap")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.fs.patch".to_owned(),
            input_json: serde_json::json!({
                "patch": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n"
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("missing write capability should fail");

    assert!(error.to_string().contains("missing FilesystemWrite"));
    Ok(())
}

#[tokio::test]
async fn native_git_status_fails_closed_without_verified_process_backend() -> Result<()> {
    let workspace = unique_workspace("git-status-executor")?;

    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.git.status".to_owned(),
            input_json: serde_json::json!({}).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .unwrap_err();

    assert_eq!(error.to_string(), "sandbox.backend_unavailable");
    Ok(())
}

#[tokio::test]
async fn native_git_diff_fails_closed_before_pathspec_validation() -> Result<()> {
    let workspace = unique_workspace("git-diff-invalid-executor")?;

    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.git.diff".to_owned(),
            input_json: serde_json::json!({
                "scope": "working_tree",
                "pathspecs": ["../escape.txt"]
            })
            .to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("invalid pathspec should fail");

    assert_eq!(error.to_string(), "sandbox.backend_unavailable");
    Ok(())
}

#[tokio::test]
async fn native_git_status_fails_closed_before_repository_discovery() -> Result<()> {
    let workspace = unique_workspace("git-missing-executor")?;

    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.git.status".to_owned(),
            input_json: serde_json::json!({}).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .unwrap_err();

    assert_eq!(error.to_string(), "sandbox.backend_unavailable");
    Ok(())
}

#[tokio::test]
async fn workspace_binding_native_git_still_fails_closed_without_process_backend() -> Result<()> {
    let authorization_root = unique_workspace("git-binding")?;
    let working_directory = authorization_root.join("nested");
    std::fs::create_dir_all(&working_directory)?;

    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.git.status".to_owned(),
            input_json: serde_json::json!({}).to_string(),
            context: test_context_with_binding(
                &authorization_root,
                &working_directory,
                SandboxProfile::filesystem_read(),
            ),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .unwrap_err();

    assert_eq!(error.to_string(), "sandbox.backend_unavailable");
    Ok(())
}

#[tokio::test]
async fn native_fs_tools_reject_workspace_escape_paths() -> Result<()> {
    let workspace = unique_workspace("fs-boundary")?;
    let read_error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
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
            max_result_bytes: None,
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
            max_result_bytes: None,
            tool_name: "native.fs.read".to_owned(),
            input_json: serde_json::json!({ "path": "large.txt" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["bytes"], 70_000);
    assert_eq!(output["truncated"], true);
    // The JSON envelope shares the 64 KiB budget with content; resume at the actual prefix.
    let returned = output["content"].as_str().expect("content").len();
    assert!(returned > 0 && returned <= 65_536);
    assert!(result.output_json.len() <= 65_536);
    assert_eq!(output["next_offset_bytes"], returned as u64);
    Ok(())
}

#[tokio::test]
async fn native_shell_run_is_unavailable_without_typed_bridge() -> Result<()> {
    let workspace = unique_workspace("shell-denied")?;
    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({ "command": "echo must-not-run" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::workspace_shell()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await
        .expect_err("legacy native shell path must remain unavailable");

    assert_eq!(error.to_string(), "sandbox.backend_unavailable");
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

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_verbose_shell_output() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor;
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
                "stderr_truncated": false,
                "sandbox_working_directory": "/workspace",
                "workspace_view": "isolated_snapshot",
                "host_absolute_paths_available": false,
                "workspace_path_hint": "Use relative paths under /workspace."
            })
            .to_string(),
            reduction_policy: zen_agent_domain::ContextReductionPolicy::default(),
        })
        .await?;

    assert!(result.compacted_output_json.len() < result.evidence.original_byte_count);
    assert_eq!(
        result.evidence.rule,
        ToolOutputCompactionRule::ShellOutputHeadTail
    );
    let compacted: serde_json::Value = serde_json::from_str(&result.compacted_output_json)?;
    assert_eq!(compacted["sandbox_working_directory"], "/workspace");
    assert_eq!(compacted["workspace_view"], "isolated_snapshot");
    assert_eq!(compacted["host_absolute_paths_available"], false);
    assert_eq!(
        compacted["workspace_path_hint"],
        "Use relative paths under /workspace."
    );
    Ok(())
}

#[tokio::test]
async fn builtin_tool_output_compactor_prunes_skill_discovery_without_raw_prefix() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor;
    let result = compactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "default".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_call_id: "tool-call-discovery".to_owned(),
            tool_name: "skill.preview".to_owned(),
            original_output_json: serde_json::json!({
                "contract_kind": "skill_preview",
                "content_identity": {"stable_skill_name": "skill.safe-execution"},
                "metadata": {"display_name": "Safe execution"},
                "posture": "ready",
                "reason_codes": ["skill.preview.ready"],
                "budget": {"posture": "fits"},
                "proposal": {"proposal_id": "proposal-1"},
                "omitted_counts": {"linked_files": 0},
                "unsafe_regression_field": "SKILL_DISCOVERY_RAW_SENTINEL"
            })
            .to_string(),
            reduction_policy: zen_agent_domain::ContextReductionPolicy::default(),
        })
        .await?;

    assert_eq!(
        result.evidence.rule,
        ToolOutputCompactionRule::JsonFieldPrune
    );
    assert!(!result
        .compacted_output_json
        .contains("SKILL_DISCOVERY_RAW_SENTINEL"));
    assert!(!result.compacted_output_json.contains("selected_prefix"));
    Ok(())
}

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_native_fs_edit_outcome() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor;
    let result = compactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "default".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_call_id: "tool-call-edit".to_owned(),
            tool_name: "native.fs.edit".to_owned(),
            original_output_json: serde_json::json!({
                "contract_kind": "coder_mutation_outcome",
                "tool_name": "native.fs.edit",
                "status": "applied",
                "reason_code": "applied",
                "message": "edit applied",
                "approval_id": "approval-1",
                "changed_files": [{
                    "path": "note.txt",
                    "old_sha256": "old",
                    "new_sha256": "new",
                    "byte_delta": 1
                }],
                "rollback_hint": {
                    "kind": "replace_text",
                    "path": "note.txt",
                    "old_text": "before",
                    "new_text": "after"
                },
                "large_internal_trace": "x".repeat(4096)
            })
            .to_string(),
            reduction_policy: zen_agent_domain::ContextReductionPolicy::default(),
        })
        .await?;

    let compacted: serde_json::Value = serde_json::from_str(&result.compacted_output_json)?;
    assert_eq!(
        result.evidence.rule,
        ToolOutputCompactionRule::JsonFieldPrune
    );
    assert_eq!(compacted["contract_kind"], "coder_mutation_outcome");
    assert_eq!(compacted["summary_kind"], "coder_mutation_summary");
    assert_eq!(compacted["status"], "applied");
    assert_eq!(compacted["changed_files"][0]["path"], "note.txt");
    assert!(compacted.get("large_internal_trace").is_none());
    assert!(result.compacted_output_json.len() < result.evidence.original_byte_count);
    Ok(())
}

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_native_fs_patch_outcome() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor;
    let result = compactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "default".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_call_id: "tool-call-patch".to_owned(),
            tool_name: "native.fs.patch".to_owned(),
            original_output_json: serde_json::json!({
                "contract_kind": "coder_mutation_outcome",
                "tool_name": "native.fs.patch",
                "status": "applied",
                "reason_code": "coder.fs.apply.succeeded",
                "message": "patch applied",
                "approval_id": "approval-1",
                "changed_files": [{
                    "path": "src/lib.rs",
                    "before_hash": "sha256:old",
                    "after_hash": "sha256:new",
                    "changed_lines": 2,
                    "changed_bytes": 16
                }],
                "rollback_hint": {
                    "kind": "RestorePreviousContents",
                    "before_hashes": { "src/lib.rs": "sha256:old" }
                },
                "large_internal_trace": "x".repeat(4096)
            })
            .to_string(),
            reduction_policy: zen_agent_domain::ContextReductionPolicy::default(),
        })
        .await?;

    let compacted: serde_json::Value = serde_json::from_str(&result.compacted_output_json)?;
    assert_eq!(
        result.evidence.rule,
        ToolOutputCompactionRule::JsonFieldPrune
    );
    assert_eq!(compacted["contract_kind"], "coder_mutation_outcome");
    assert_eq!(compacted["summary_kind"], "coder_mutation_summary");
    assert_eq!(compacted["tool_name"], "native.fs.patch");
    assert_eq!(compacted["changed_files"][0]["path"], "src/lib.rs");
    assert!(compacted.get("large_internal_trace").is_none());
    Ok(())
}

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_filesystem_grep_output() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor;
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
            reduction_policy: zen_agent_domain::ContextReductionPolicy::default(),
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
    let compactor = BuiltinToolOutputCompactor;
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
            reduction_policy: zen_agent_domain::ContextReductionPolicy::default(),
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
    let compactor = BuiltinToolOutputCompactor;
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
            reduction_policy: zen_agent_domain::ContextReductionPolicy::default(),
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
