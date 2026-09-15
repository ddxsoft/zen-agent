use std::path::PathBuf;

#[test]
fn extension_product_sources_contain_no_host_process_constructor() {
    let crates_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    for relative in [
        "zen-agent-adapters/src/tools/local_skill_executable_tool_executor.rs",
        "zen-agent-adapters/src/tools/local_plugin_executable_tool_executor.rs",
    ] {
        let source = std::fs::read_to_string(crates_root.join(relative)).expect("executor source");
        assert!(
            !source.contains("tokio::process::Command::new"),
            "{relative}"
        );
        assert!(!source.contains("command.spawn()"), "{relative}");
        assert!(!source.contains("child.wait_with_output()"), "{relative}");
    }
}

#[test]
fn tool_service_keeps_untyped_extensions_at_the_m6_admission_boundary() {
    let source = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/app/services/tool.rs"),
    )
    .expect("tool service source");
    let boundary = source
        .find("process_backend_requires_v0200_authority")
        .expect("typed process authority boundary");
    let typed = source
        .find("execute_scoped_process_continuation")
        .expect("M6 typed continuation route");
    assert!(source[typed..boundary].contains("execute_extension_one_shot(request)"));
    let legacy_call = source[boundary..]
        .find("self.deps.executor.execute_tool(request)")
        .expect("non-process legacy executor call");
    let denial = source[boundary..]
        .find("approval.execution_admission_denied")
        .expect("untyped extension denial");

    assert!(denial < legacy_call);
}
