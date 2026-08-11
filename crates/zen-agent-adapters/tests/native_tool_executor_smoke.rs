use anyhow::Result;
use zen_agent_adapters::{
    BuiltinToolOutputCompactor, LocalSkillExecutableToolExecutor, NativeToolExecutor,
};
use zen_agent_domain::{
    CoderMutationReasonCode, ExecutableSourceKind, ExecutableSourceReasonCode,
    ExecutableSourceState, LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, SandboxProfile, ToolBackend, ToolOutputCompactionRule,
    ToolPermissionLevel, ToolSource,
};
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
fn windows_native_shell_run_program_is_pwsh() {
    assert_eq!(
        zen_agent_adapters::windows_native_shell_program(),
        "pwsh",
        "native.shell.run must fix Windows host to PowerShell 7+ (pwsh), not Windows PowerShell 5.1"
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
async fn native_git_status_returns_readonly_git_output() -> Result<()> {
    let workspace = unique_workspace("git-status-executor")?;
    init_git_workspace(&workspace)?;
    std::fs::write(workspace.join("note.txt"), "hello\n")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.git.status".to_owned(),
            input_json: serde_json::json!({}).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "readonly_git_output");
    assert_eq!(output["tool_name"], "native.git.status");
    assert_eq!(output["query_kind"], "status");
    assert_eq!(output["state"], "ready");
    assert!(output["stdout"].as_str().unwrap().contains("note.txt"));
    Ok(())
}

#[tokio::test]
async fn native_git_diff_rejects_invalid_pathspec() -> Result<()> {
    let workspace = unique_workspace("git-diff-invalid-executor")?;
    init_git_workspace(&workspace)?;

    let error = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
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

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::GitPathspecInvalid.as_str()));
    Ok(())
}

#[tokio::test]
async fn native_git_status_reports_repo_missing_without_error() -> Result<()> {
    let workspace = unique_workspace("git-missing-executor")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.git.status".to_owned(),
            input_json: serde_json::json!({}).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "readonly_git_output");
    assert_eq!(output["state"], "repo_missing");
    assert_eq!(output["reason_code"], "coder.git.repo_missing");
    Ok(())
}

#[tokio::test]
async fn workspace_binding_native_git_discovers_repository_from_working_directory() -> Result<()> {
    let authorization_root = unique_workspace("git-binding")?;
    init_git_workspace(&authorization_root)?;
    let working_directory = authorization_root.join("nested");
    std::fs::create_dir_all(&working_directory)?;
    std::fs::write(working_directory.join("note.txt"), "hello\n")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.git.status".to_owned(),
            input_json: serde_json::json!({}).to_string(),
            context: test_context_with_binding(
                &authorization_root,
                &working_directory,
                SandboxProfile::filesystem_read(),
            ),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["state"], "ready");
    assert_eq!(
        std::fs::canonicalize(output["repo_root"].as_str().unwrap())?,
        std::fs::canonicalize(&authorization_root)?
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
#[cfg(windows)]
async fn native_shell_run_on_windows_uses_powershell_7_and_supports_and_operator() -> Result<()> {
    let workspace = unique_workspace("shell-pwsh7")?;
    // PS 7+ language: `&&` short-circuit. Windows PowerShell 5.1 rejects this.
    let command = "$PSVersionTable.PSVersion.Major -ge 7; 'ok' && 'chained'";

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({ "command": command }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::workspace_shell()),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(
        output["exit_code"],
        0,
        "stderr={}",
        output["stderr"].as_str().unwrap_or("")
    );
    let stdout = output["stdout"].as_str().expect("stdout");
    assert!(
        stdout.contains("True") || stdout.contains("true"),
        "expected PS major >= 7 indicator in stdout: {stdout}"
    );
    assert!(
        stdout.contains("chained"),
        "expected PowerShell 7 && chain to run, stdout={stdout}"
    );
    assert_eq!(output["shell_host"], "pwsh");
    Ok(())
}

#[tokio::test]
async fn workspace_binding_native_shell_executes_from_working_directory() -> Result<()> {
    let authorization_root = unique_workspace("shell-binding")?;
    let working_directory = authorization_root.join("nested");
    std::fs::create_dir_all(&working_directory)?;
    let command = if cfg!(windows) {
        "Get-Location | Select-Object -ExpandProperty Path"
    } else {
        "pwd"
    };

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({ "command": command }).to_string(),
            context: test_context_with_binding(
                &authorization_root,
                &working_directory,
                SandboxProfile::workspace_shell(),
            ),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["exit_code"], 0);
    assert!(output["stdout"]
        .as_str()
        .unwrap()
        .trim()
        .contains(&working_directory.to_string_lossy().to_string()));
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

fn init_git_workspace(workspace: &std::path::Path) -> Result<()> {
    run_git(workspace, &["init", "-q"])?;
    run_git(workspace, &["config", "user.email", "test@example.com"])?;
    run_git(workspace, &["config", "user.name", "Test User"])?;
    Ok(())
}

fn run_git(workspace: &std::path::Path, args: &[&str]) -> Result<()> {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(workspace)
        .status()?;
    if !status.success() {
        anyhow::bail!("git command failed: {:?}", args);
    }
    Ok(())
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

fn skill_executable_source(
    command: &str,
    max_result_bytes: Option<usize>,
) -> LocalExecutableSourceSnapshot {
    let manifest = LocalExecutableToolManifestSnapshot {
        source_kind: ExecutableSourceKind::SkillPackageLocal,
        source_id: "skill.executable".to_owned(),
        source_version: "1.0.0".to_owned(),
        tool_stable_id: "echo".to_owned(),
        display_name: "Skill Echo".to_owned(),
        normalized_tool_name: "skill.executable.echo".to_owned(),
        source: ToolSource::SkillPackage,
        entrypoint: LocalExecutableEntrypointRef {
            command: command.to_owned(),
            args: Vec::new(),
            working_dir_ref: Some("package_root".to_owned()),
            runtime_kind: None,
            script_entrypoint: None,
            resolved_runtime_executable_path: None,
        },
        input_schema_version: "local_executable.input.v1".to_owned(),
        output_contract_version: "local_executable.output.v1".to_owned(),
        permission_level: ToolPermissionLevel::Execute,
        toolset: "skill.local".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_hint: true,
        max_result_bytes,
        timeout_ms: 3_000,
        default_compaction_rule: "local_executable_summary".to_owned(),
        concurrency_safe: true,
        required_env_names: vec!["SKILL_ECHO_TOKEN".to_owned()],
        required_config_keys: vec!["skill.echo.mode".to_owned()],
        trust_policy_ref: Some("trust.skill.executable".to_owned()),
        state: ExecutableSourceState::CatalogVisible,
        reason_code: ExecutableSourceReasonCode::CatalogVisible,
        redaction_marker: "[REDACTED:skill.executable]".to_owned(),
        runtime_resolution: None,
    };
    LocalExecutableSourceSnapshot {
        source_kind: ExecutableSourceKind::SkillPackageLocal,
        source_id: "skill.executable".to_owned(),
        source_version: "1.0.0".to_owned(),
        display_name: "Skill executable".to_owned(),
        enabled: true,
        state: ExecutableSourceState::CatalogVisible,
        reason_code: ExecutableSourceReasonCode::CatalogVisible,
        trust_policy_ref: Some("trust.skill.executable".to_owned()),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_count: 1,
        tool_count: 1,
        tools: vec![manifest],
        next_action: None,
    }
}

#[cfg(windows)]
fn write_command(path: &std::path::Path, body: &str) -> Result<()> {
    std::fs::write(path, format!("@echo off\r\n{body}\r\n"))?;
    Ok(())
}

#[cfg(not(windows))]
fn write_command(path: &std::path::Path, body: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n"))?;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions)?;
    Ok(())
}

#[tokio::test]
async fn local_skill_executable_tool_returns_bounded_success_evidence() -> Result<()> {
    let workspace = unique_workspace("skill-exec-success")?;
    let command_name = if cfg!(windows) { "echo.cmd" } else { "echo.sh" };
    write_command(&workspace.join(command_name), "echo local skill ok")?;
    let executor = LocalSkillExecutableToolExecutor::new(vec![skill_executable_source(
        command_name,
        Some(8192),
    )]);

    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "skill.executable.echo".to_owned(),
            input_json: "{}".to_owned(),
            context: test_context_with_root(&workspace, SandboxProfile::local_process()),
            backend: Some(ToolBackend::LocalSkillExecutable),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "local_executable_tool_output");
    assert_eq!(output["source_kind"], "skill_package.local");
    assert_eq!(output["tool_name"], "skill.executable.echo");
    assert_eq!(
        output["reason_code"],
        "executable_source.execution.succeeded"
    );
    assert!(output["stdout"]
        .as_str()
        .unwrap_or_default()
        .contains("local skill ok"));
    assert_eq!(output["redaction_marker"], "[REDACTED:skill.executable]");
    assert!(!result.is_failed());
    Ok(())
}

#[tokio::test]
async fn local_skill_executable_tool_fails_closed_without_local_process_sandbox() -> Result<()> {
    let workspace = unique_workspace("skill-exec-sandbox")?;
    let command_name = if cfg!(windows) { "echo.cmd" } else { "echo.sh" };
    write_command(&workspace.join(command_name), "echo should-not-run")?;
    let executor = LocalSkillExecutableToolExecutor::new(vec![skill_executable_source(
        command_name,
        Some(8192),
    )]);

    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "skill.executable.echo".to_owned(),
            input_json: "{}".to_owned(),
            context: test_context_with_root(&workspace, SandboxProfile::no_external_access()),
            backend: Some(ToolBackend::LocalSkillExecutable),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(
        output["reason_code"],
        "executable_source.sandbox.missing_capability"
    );
    assert!(result.is_failed());
    Ok(())
}

#[tokio::test]
async fn local_skill_executable_tool_preserves_failure_evidence() -> Result<()> {
    let workspace = unique_workspace("skill-exec-failure")?;
    let command_name = if cfg!(windows) { "fail.cmd" } else { "fail.sh" };
    write_command(
        &workspace.join(command_name),
        if cfg!(windows) {
            "echo boom 1>&2\r\nexit /b 7"
        } else {
            "echo boom >&2\nexit 7"
        },
    )?;
    let executor = LocalSkillExecutableToolExecutor::new(vec![skill_executable_source(
        command_name,
        Some(8192),
    )]);

    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "skill.executable.echo".to_owned(),
            input_json: "{}".to_owned(),
            context: test_context_with_root(&workspace, SandboxProfile::local_process()),
            backend: Some(ToolBackend::LocalSkillExecutable),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert!(result.is_failed());
    assert_eq!(output["exit_status"], 7);
    assert_eq!(output["reason_code"], "executable_source.execution.failed");
    assert_eq!(
        output["failure_chain"],
        "local executable returned non-zero status"
    );
    assert_eq!(
        output["recovery_hint"],
        "Inspect stderr and executable arguments."
    );
    Ok(())
}

#[tokio::test]
async fn local_skill_executable_tool_marks_truncated_output() -> Result<()> {
    let workspace = unique_workspace("skill-exec-truncated")?;
    let command_name = if cfg!(windows) { "long.cmd" } else { "long.sh" };
    write_command(
        &workspace.join(command_name),
        "echo abcdefghijklmnopqrstuvwxyz",
    )?;
    let executor =
        LocalSkillExecutableToolExecutor::new(vec![skill_executable_source(command_name, Some(8))]);

    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "skill.executable.echo".to_owned(),
            input_json: "{}".to_owned(),
            context: test_context_with_root(&workspace, SandboxProfile::local_process()),
            backend: Some(ToolBackend::LocalSkillExecutable),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert!(!result.is_failed());
    assert_eq!(output["truncated"], true);
    assert_eq!(output["returned_bytes"], 8);
    assert_eq!(output["reason_code"], "executable_source.output.truncated");
    Ok(())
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
            reduction_policy: zen_agent_domain::ContextReductionPolicy::default(),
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
async fn builtin_tool_output_compactor_prunes_skill_discovery_without_raw_prefix() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor::default();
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
    let compactor = BuiltinToolOutputCompactor::default();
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
    let compactor = BuiltinToolOutputCompactor::default();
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
