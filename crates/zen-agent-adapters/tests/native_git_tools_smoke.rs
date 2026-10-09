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
fn v0220_git_inputs_normalize_closed_queries_and_reject_irrelevant_fields() -> Result<()> {
    use zen_agent_adapters::parse_native_git_input;
    use zen_agent_domain::{ReadonlyGitDiffScope, ReadonlyGitQueryKind};
    let status = parse_native_git_input("native.git.status", "{}")?;
    assert!(status.include_branch);
    assert_eq!(status.query_kind, ReadonlyGitQueryKind::Status);
    assert_eq!(status.max_output_bytes, 65_536);
    assert!(
        !parse_native_git_input("native.git.status", r#"{"include_branch":false}"#)?.include_branch
    );
    let log = parse_native_git_input("native.git.log", "{}")?;
    assert_eq!(log.ref_name.as_deref(), Some("HEAD"));
    assert_eq!(log.max_count, 20);
    assert_eq!(
        parse_native_git_input("native.git.diff", "{}")?.scope,
        ReadonlyGitDiffScope::WorkingTree
    );
    assert_eq!(
        parse_native_git_input(
            "native.git.diff",
            r#"{"scope":"staged","pathspecs":["src/lib.rs"]}"#
        )?
        .scope,
        ReadonlyGitDiffScope::Staged
    );
    let show = parse_native_git_input("native.git.show", r#"{"ref":"HEAD","path":"notes.txt"}"#)?;
    assert_eq!(show.ref_name.as_deref(), Some("HEAD"));
    assert_eq!(show.pathspecs, ["notes.txt"]);
    assert_eq!(
        parse_native_git_input("native.git.log", r#"{"max_count":100}"#)?.max_count,
        100
    );
    for (tool, raw) in [
        ("native.git.show", r#"{"ref":"HEAD","ref_name":"main"}"#),
        (
            "native.git.show",
            r#"{"ref_name":"HEAD","executable":"git"}"#,
        ),
        ("native.git.status", r#"{"ref_name":"HEAD"}"#),
        ("native.git.status", r#"{"include_branch":"yes"}"#),
        ("native.git.log", r#"{"max_count":101}"#),
        ("native.git.log", r#"{"max_count":0}"#),
        ("native.git.log", r#"{"max_count":-1}"#),
        ("native.git.log", r#"{"max_count":null}"#),
        ("native.git.log", r#"{"max_output_bytes":0}"#),
        ("native.git.log", r#"{"max_output_bytes":65537}"#),
        ("native.git.log", r#"{"ref_name":"HEAD~1"}"#),
        ("native.git.diff", r#"{"scope":"cached"}"#),
        ("native.git.diff", r#"{"scope":null}"#),
        ("native.git.diff", r#"{"pathspecs":[":(glob)*"]}"#),
        ("native.git.diff", r#"{"pathspecs":["../escape"]}"#),
        ("native.git.show", r#"{"ref_name":"HEAD","path":".env"}"#),
        ("native.git.show", r#"{"ref_name":"HEAD","path":null}"#),
        ("native.git.unknown", "{}"),
    ] {
        assert!(parse_native_git_input(tool, raw).is_err(), "{tool} {raw}");
    }
    Ok(())
}

#[test]
fn v0220_git_show_legacy_ref_is_an_explicit_alias() -> Result<()> {
    let parsed: NativeGitShowInput = serde_json::from_str(r#"{"ref":"HEAD","path":"notes.txt"}"#)?;
    assert_eq!(parsed.ref_name, "HEAD");
    assert!(
        serde_json::from_str::<NativeGitShowInput>(r#"{"ref":"HEAD","ref_name":"main"}"#).is_err()
    );
    Ok(())
}

#[tokio::test]
async fn v0220_registered_git_show_schema_uses_ref_name() -> Result<()> {
    use zen_agent_ports::ToolRegistryPort;
    let registry =
        zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();
    let spec = registry
        .get_tool("native.git.show")
        .await?
        .expect("registered show");
    let raw = spec
        .input_schema
        .raw_json_schema
        .expect("strict raw Git schema");
    assert!(raw["properties"].get("ref_name").is_some());
    assert!(raw["properties"].get("ref").is_none());
    assert_eq!(raw["required"], serde_json::json!(["ref_name"]));
    assert_eq!(raw["additionalProperties"], false);
    Ok(())
}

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
