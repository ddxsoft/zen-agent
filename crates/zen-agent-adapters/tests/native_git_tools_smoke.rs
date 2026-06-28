use anyhow::Result;
use zen_agent_adapters::{
    query_native_git_diff, query_native_git_log, query_native_git_show, query_native_git_status,
    BuiltinToolOutputCompactor, NativeGitDiffInput, NativeGitLogInput, NativeGitShowInput,
    NativeGitStatusInput,
};
use zen_agent_domain::ToolOutputCompactionRule;
use zen_agent_domain::{CoderMutationReasonCode, ReadonlyGitOutputState};
use zen_agent_ports::{ToolOutputCompactionRequest, ToolOutputCompactorPort};

#[test]
fn native_git_status_returns_structured_summary() -> Result<()> {
    let workspace = init_git_workspace("git-status")?;
    std::fs::write(workspace.join("note.txt"), "hello\n")?;

    let result = query_native_git_status(
        &workspace,
        NativeGitStatusInput {
            include_branch: true,
            max_output_bytes: Some(4096),
        },
    )?;

    assert_eq!(result.summary.state, ReadonlyGitOutputState::Ready);
    assert_eq!(result.summary.query_kind.as_str(), "status");
    assert!(result.output_text.contains("note.txt"));
    Ok(())
}

#[test]
fn native_git_log_returns_bounded_history() -> Result<()> {
    let workspace = init_git_workspace("git-log")?;
    commit_file(&workspace, "one.txt", "one\n", "one")?;
    commit_file(&workspace, "two.txt", "two\n", "two")?;

    let result = query_native_git_log(
        &workspace,
        NativeGitLogInput {
            max_count: Some(1),
            ref_name: Some("HEAD".to_owned()),
            max_output_bytes: Some(4096),
        },
    )?;

    assert_eq!(result.summary.state, ReadonlyGitOutputState::Ready);
    assert_eq!(result.summary.query_kind.as_str(), "log");
    assert_eq!(result.output_text.lines().count(), 1);
    Ok(())
}

#[test]
fn native_git_diff_returns_bounded_diff() -> Result<()> {
    let workspace = init_git_workspace("git-diff")?;
    commit_file(&workspace, "note.txt", "old\n", "base")?;
    std::fs::write(workspace.join("note.txt"), "new\n")?;

    let result = query_native_git_diff(
        &workspace,
        NativeGitDiffInput {
            scope: Some("working_tree".to_owned()),
            pathspecs: vec!["note.txt".to_owned()],
            max_output_bytes: Some(4096),
        },
    )?;

    assert_eq!(result.summary.state, ReadonlyGitOutputState::Ready);
    assert_eq!(result.summary.query_kind.as_str(), "diff");
    assert!(result.output_text.contains("-old"));
    assert!(result.output_text.contains("+new"));
    Ok(())
}

#[test]
fn native_git_show_returns_bounded_object_or_file() -> Result<()> {
    let workspace = init_git_workspace("git-show")?;
    commit_file(&workspace, "note.txt", "show-me\n", "base")?;

    let result = query_native_git_show(
        &workspace,
        NativeGitShowInput {
            ref_name: "HEAD".to_owned(),
            path: Some("note.txt".to_owned()),
            max_output_bytes: Some(4096),
        },
    )?;

    assert_eq!(result.summary.state, ReadonlyGitOutputState::Ready);
    assert_eq!(result.summary.query_kind.as_str(), "show");
    assert!(result.output_text.contains("show-me"));
    Ok(())
}

#[test]
fn native_git_repo_missing_returns_reason_code() -> Result<()> {
    let workspace = unique_workspace("git-missing")?;
    let result = query_native_git_status(
        &workspace,
        NativeGitStatusInput {
            include_branch: true,
            max_output_bytes: Some(4096),
        },
    )?;

    assert_eq!(result.summary.state, ReadonlyGitOutputState::RepoMissing);
    assert_eq!(
        result.summary.reason_code.map(|code| code.as_str()),
        Some(CoderMutationReasonCode::GitRepoMissing.as_str())
    );
    Ok(())
}

#[test]
fn native_git_rejects_invalid_ref() -> Result<()> {
    let workspace = init_git_workspace("git-invalid-ref")?;
    let error = query_native_git_log(
        &workspace,
        NativeGitLogInput {
            max_count: Some(1),
            ref_name: Some("HEAD~1;rm".to_owned()),
            max_output_bytes: Some(4096),
        },
    )
    .expect_err("invalid ref should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::GitRefInvalid.as_str()));
    Ok(())
}

#[test]
fn native_git_rejects_invalid_pathspec() -> Result<()> {
    let workspace = init_git_workspace("git-invalid-pathspec")?;
    let error = query_native_git_diff(
        &workspace,
        NativeGitDiffInput {
            scope: Some("working_tree".to_owned()),
            pathspecs: vec!["../escape.txt".to_owned()],
            max_output_bytes: Some(4096),
        },
    )
    .expect_err("invalid pathspec should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::GitPathspecInvalid.as_str()));
    Ok(())
}

#[test]
fn native_git_truncates_large_output() -> Result<()> {
    let workspace = init_git_workspace("git-truncate")?;
    commit_file(&workspace, "note.txt", "line\n", "base")?;
    std::fs::write(workspace.join("note.txt"), "x".repeat(8192))?;

    let result = query_native_git_diff(
        &workspace,
        NativeGitDiffInput {
            scope: Some("working_tree".to_owned()),
            pathspecs: vec!["note.txt".to_owned()],
            max_output_bytes: Some(64),
        },
    )?;

    assert_eq!(result.summary.state, ReadonlyGitOutputState::Truncated);
    assert!(result.summary.truncated);
    assert_eq!(
        result.summary.reason_code.map(|code| code.as_str()),
        Some(CoderMutationReasonCode::GitOutputTruncated.as_str())
    );
    Ok(())
}

#[test]
fn native_git_does_not_expose_mutating_commands() -> Result<()> {
    let workspace = init_git_workspace("git-mutating-boundary")?;
    let error = query_native_git_show(
        &workspace,
        NativeGitShowInput {
            ref_name: "HEAD --help".to_owned(),
            path: None,
            max_output_bytes: Some(4096),
        },
    )
    .expect_err("mutation-like input should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::GitRefInvalid.as_str()));
    Ok(())
}

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_readonly_git_output() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor::default();
    let result = compactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "default".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_call_id: "tool-call-git".to_owned(),
            tool_name: "native.git.diff".to_owned(),
            original_output_json: serde_json::json!({
                "contract_kind": "readonly_git_output",
                "tool_name": "native.git.diff",
                "query_kind": "diff",
                "state": "truncated",
                "repo_root": "E:/workspace",
                "ref_name": "HEAD",
                "pathspecs": ["src/lib.rs"],
                "stdout": "line\n".repeat(400),
                "truncated": true,
                "original_bytes": 12000,
                "output_bytes": 8000,
                "reason_code": "coder.git.output.truncated"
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
    assert_eq!(compacted["contract_kind"], "readonly_git_output");
    assert_eq!(compacted["summary_kind"], "readonly_git_summary");
    assert_eq!(compacted["tool_name"], "native.git.diff");
    assert_eq!(compacted["query_kind"], "diff");
    assert_eq!(compacted["state"], "truncated");
    assert_eq!(compacted["reason_code"], "coder.git.output.truncated");
    assert!(result.compacted_output_json.len() < result.evidence.original_byte_count);
    Ok(())
}

fn init_git_workspace(label: &str) -> Result<std::path::PathBuf> {
    let workspace = unique_workspace(label)?;
    run_git(&workspace, &["init", "-q"])?;
    run_git(&workspace, &["config", "user.email", "test@example.com"])?;
    run_git(&workspace, &["config", "user.name", "Test User"])?;
    Ok(workspace)
}

fn commit_file(
    workspace: &std::path::Path,
    path: &str,
    content: &str,
    message: &str,
) -> Result<()> {
    let target = workspace.join(path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&target, content)?;
    run_git(workspace, &["add", path])?;
    run_git(workspace, &["commit", "-q", "-m", message])?;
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

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}
