use std::path::PathBuf;

#[test]
fn product_process_continuation_dispatches_only_to_typed_bridge_methods() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(root.join("src/app/services/tool.rs")).unwrap();
    let start = source
        .find("async fn execute_scoped_process_continuation")
        .expect("scoped process continuation");
    let end = source[start..]
        .find("async fn admit_constrained_process")
        .map(|offset| start + offset)
        .expect("continuation end");
    let route = &source[start..end];

    for required in [
        "execute_shell_one_shot(request)",
        "execute_extension_one_shot(request)",
        "execute_constrained_one_shot(request)",
        "start_mcp_stdio_session(context, request)",
        "continuation.authority().clone()",
        "continuation.reusable_coverage().cloned()",
    ] {
        assert!(route.contains(required), "missing {required}");
    }
    assert!(!route.contains("executor.execute_tool"));
    assert!(!route.contains("tokio::process::Command"));
}

#[test]
fn default_catalog_does_not_advertise_the_alpha_count_tool() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    for relative in [
        "zen-agent-adapters/src/tools/static_tool_registry.rs",
        "zen-agent-adapters/src/extensions/static_extension_catalog.rs",
    ] {
        let path = root.join(relative);
        if path.exists() {
            let source = std::fs::read_to_string(&path).unwrap();
            assert!(
                !source.contains("constrained.snapshot.test"),
                "{}",
                path.display()
            );
        }
    }
    let builder = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/app/runtime_builder.rs"),
    )
    .unwrap();
    assert!(builder.contains("with_constrained_process_descriptor_for_test"));
    assert!(!builder.contains("ZEN_AGENT_M6_CONSTRAINED"));
    let fixture = zen_agent_app::constrained_process_tool_spec_for_test();
    assert_eq!(fixture.name, "constrained.snapshot.test");
    assert_eq!(fixture.scope, zen_agent_domain::ToolScope::CliRpcOnly);
    assert!(fixture.requires_approval_hint);
}

#[test]
fn legacy_process_denials_remain_after_the_typed_continuation_branch() {
    let source = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/app/services/tool.rs"),
    )
    .unwrap();
    let typed = source
        .find("else if let Some(continuation) = scoped_process_continuation")
        .unwrap();
    let shell = source[typed..]
        .find("tool_call.tool_name == \"native.shell.run\"")
        .map(|offset| typed + offset)
        .unwrap();
    let denial = source[shell..]
        .find("approval.execution_admission_denied")
        .map(|offset| shell + offset)
        .unwrap();
    let legacy = source[denial..]
        .find("self.deps.executor.execute_tool(request)")
        .map(|offset| denial + offset)
        .unwrap();
    assert!(typed < shell && shell < denial && denial < legacy);
}

#[test]
fn constrained_process_candidate_enters_independent_output_approval_wait() {
    let tool = include_str!("../src/app/services/tool.rs");
    let continuation_start = tool
        .find("async fn execute_scoped_process_continuation")
        .unwrap();
    let continuation_end = tool[continuation_start..]
        .find("async fn admit_constrained_process")
        .map(|offset| continuation_start + offset)
        .unwrap();
    let continuation = &tool[continuation_start..continuation_end];
    assert!(continuation.contains("coordinated.output_candidate"));
    let execution_start = tool.find("async fn execute_allowed_tool_request").unwrap();
    let execution_end = tool[execution_start..]
        .find("async fn execute_memory_recall_tool")
        .map(|offset| execution_start + offset)
        .unwrap();
    let execution = &tool[execution_start..execution_end];
    assert!(execution.contains("admit_brokered_output"));
    assert!(execution.contains("RegisteredToolExecutionResult::WaitingApproval"));
    assert!(execution.contains("request_scoped_process_approval"));
}

#[test]
fn opaque_shell_approval_is_scoped_and_once_only_before_legacy_policy() {
    let tool = include_str!("../src/app/services/tool.rs");
    let call = tool
        .find(".admit_opaque_shell(")
        .expect("native.shell.run must admit a scoped request");
    let legacy = tool
        .find(".request_policy_tool_approval(")
        .expect("legacy policy approval remains for non-shell tools");
    assert!(call < legacy);
    let body_start = tool
        .find("async fn admit_opaque_shell")
        .expect("opaque shell admission");
    let body_end = tool[body_start..]
        .find("\n    async fn ")
        .map(|offset| body_start + offset)
        .unwrap_or(tool.len());
    let body = &tool[body_start..body_end];
    assert!(body.contains("reusable_candidate: None"));
    assert!(body.contains("reusable_coverage: None"));
    assert!(body.contains("prepare_opaque_shell"));
    let denial = tool
        .find("tool_call.tool_name == \"native.shell.run\"")
        .expect("untyped shell execution denial");
    assert!(tool[denial..].contains("approval.execution_admission_denied"));
}

#[test]
fn approved_output_response_rebuilds_from_binding_and_uses_production_broker() {
    let task = include_str!("../src/app/services/task.rs");
    assert!(task.contains("get_pending_output_binding"));
    assert!(task.contains("prepare_brokered_output_approval"));
    assert!(task.contains("resume_brokered_output"));
    assert!(task.contains("apply_brokered_output"));
    assert!(task.contains("discard_brokered_output_candidate"));
}
