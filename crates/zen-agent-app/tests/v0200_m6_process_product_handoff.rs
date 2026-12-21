use std::path::PathBuf;

#[test]
fn product_process_continuation_dispatches_only_to_typed_bridge_methods() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(
        root.join("src/app/services/tool/container_dispatcher/process/continuation.rs"),
    )
    .unwrap();
    let start = source
        .find("async fn execute_scoped_process_continuation")
        .expect("scoped process continuation");
    let route = &source[start..];

    for required in [
        // The shell route delegates to the owned streaming continuation, which
        // calls the typed bridge raw one-shot entrypoint.
        "execute_shell_one_shot_continuation(",
        "execute_shell_one_shot_raw(request)",
        "execute_extension_one_shot(request)",
        "execute_constrained_one_shot(request)",
        "start_mcp_stdio_session(context.clone(), request)",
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
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/app/services/tool/container_dispatcher/mod.rs"),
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
fn opaque_shell_approval_is_scoped_and_once_only_before_legacy_policy() {
    let admission = include_str!("../src/app/services/tool/admission_gate.rs");
    let call = admission
        .find(".admit_opaque_shell(")
        .expect("native.shell.run must admit a scoped request");
    let legacy = admission
        .find(".request_policy_tool_approval(")
        .expect("legacy policy approval remains for non-shell tools");
    assert!(call < legacy);
    let body_start = admission
        .find("async fn admit_opaque_shell")
        .expect("opaque shell admission");
    let body_end = admission[body_start..]
        .find("\n    pub(crate) async fn ")
        .or_else(|| admission[body_start..].find("\n    async fn "))
        .map(|offset| body_start + offset)
        .unwrap_or(admission.len());
    let body = &admission[body_start..body_end];
    // v0.31.0: only the execpolicy-classified `ShellReadOnly` path may publish
    // family-scoped reusable session coverage; opaque native and Docker shells
    // stay once-only, so the opaque admission keeps forwarding the prepared
    // reusable fields (which those paths always set to `None`).
    assert!(body.contains("reusable_candidate"));
    assert!(body.contains("reusable_coverage"));
    assert!(body.contains("prepare_opaque_shell"));
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for relative in [
        "src/app/opaque_shell_admission/native.rs",
        "src/app/opaque_shell_admission/docker.rs",
    ] {
        let source = std::fs::read_to_string(root.join(relative)).unwrap();
        assert!(
            source.contains("reusable_candidate: None"),
            "{relative} must keep opaque shells once-only"
        );
        assert!(
            source.contains("reusable_coverage: None"),
            "{relative} must keep opaque shells once-only"
        );
    }
    let dispatcher = include_str!("../src/app/services/tool/container_dispatcher/mod.rs");
    let denial = dispatcher
        .find("tool_call.tool_name == \"native.shell.run\"")
        .expect("untyped shell execution denial");
    assert!(dispatcher[denial..].contains("approval.execution_admission_denied"));
}

#[test]
fn constrained_process_descriptor_stays_internal_and_shrinks_public_test_exports() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let app_mod = std::fs::read_to_string(root.join("src/app/mod.rs")).unwrap();
    assert!(
        app_mod.contains("pub(crate) mod constrained_process_descriptor;"),
        "constrained_process_descriptor module must be pub(crate)"
    );
    assert!(
        !app_mod.contains("pub mod constrained_process_descriptor;"),
        "constrained_process_descriptor must not be a public module"
    );
    let lib_rs = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    assert!(
        !lib_rs.contains("ConstrainedProcessDescriptorForTest"),
        "ConstrainedProcessDescriptorForTest root export must be retired"
    );
    assert!(
        !lib_rs.contains("ConstrainedProcessBuildContextForTest"),
        "ConstrainedProcessBuildContextForTest root export must be retired"
    );
    assert!(
        !root.join("tests/v0200_m6_constrained_process_reuse.rs").exists(),
        "pure constrained descriptor tests must live inside constrained_process_descriptor.rs::tests"
    );
}
