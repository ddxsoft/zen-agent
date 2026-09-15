use anyhow::Result;
use tempfile::TempDir;
use zen_agent_adapters::{
    query_native_git_diff, query_native_git_log, query_native_git_show, query_native_git_status,
    BuiltinToolOutputCompactor, NativeGitDiffInput, NativeGitLogInput, NativeGitShowInput,
    NativeGitStatusInput,
};
use zen_agent_domain::ToolOutputCompactionRule;
use zen_agent_ports::{ToolOutputCompactionRequest, ToolOutputCompactorPort};

const BACKEND_UNAVAILABLE: &str = "sandbox.backend_unavailable";

#[test]
fn native_git_status_is_unavailable_without_verified_process_backend() -> Result<()> {
    let workspace = TempDir::new()?;
    let error = query_native_git_status(
        workspace.path(),
        NativeGitStatusInput {
            include_branch: true,
            max_output_bytes: Some(4096),
        },
    )
    .unwrap_err();

    assert_eq!(error.to_string(), BACKEND_UNAVAILABLE);
    Ok(())
}

#[test]
fn native_git_log_is_unavailable_before_ref_validation() -> Result<()> {
    let workspace = TempDir::new()?;
    let error = query_native_git_log(
        workspace.path(),
        NativeGitLogInput {
            max_count: Some(1),
            ref_name: Some("HEAD~1;rm".to_owned()),
            max_output_bytes: Some(4096),
        },
    )
    .unwrap_err();

    assert_eq!(error.to_string(), BACKEND_UNAVAILABLE);
    Ok(())
}

#[test]
fn native_git_diff_is_unavailable_before_path_validation() -> Result<()> {
    let workspace = TempDir::new()?;
    let error = query_native_git_diff(
        workspace.path(),
        NativeGitDiffInput {
            scope: Some("working_tree".to_owned()),
            pathspecs: vec!["../escape.txt".to_owned()],
            max_output_bytes: Some(4096),
        },
    )
    .unwrap_err();

    assert_eq!(error.to_string(), BACKEND_UNAVAILABLE);
    Ok(())
}

#[test]
fn native_git_show_is_unavailable_without_verified_process_backend() -> Result<()> {
    let workspace = TempDir::new()?;
    let error = query_native_git_show(
        workspace.path(),
        NativeGitShowInput {
            ref_name: "HEAD".to_owned(),
            path: Some("note.txt".to_owned()),
            max_output_bytes: Some(4096),
        },
    )
    .unwrap_err();

    assert_eq!(error.to_string(), BACKEND_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn builtin_tool_output_compactor_summarizes_readonly_git_output() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor;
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
