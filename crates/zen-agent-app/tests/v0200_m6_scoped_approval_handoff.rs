use std::{fs, path::PathBuf};

fn app_source(relative: &str) -> String {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut source = fs::read_to_string(manifest_dir.join(relative)).unwrap();
    if let Some(stem) = relative
        .strip_prefix("src/app/services/")
        .and_then(|name| name.strip_suffix(".rs"))
    {
        let dir = manifest_dir.join("src/app/services").join(stem);
        if dir.is_dir() {
            let mut entries: Vec<_> = fs::read_dir(&dir)
                .unwrap()
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| {
                    path.extension().and_then(|ext| ext.to_str()) == Some("rs")
                        && !path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name == "tests.rs" || name.ends_with("_tests.rs"))
                })
                .collect();
            entries.sort();
            for path in entries {
                source.push('\n');
                source.push_str(&fs::read_to_string(path).unwrap());
            }
        }
    }
    source
}

#[test]
fn handoff_has_two_outcomes_and_never_dual_writes_legacy_authority() {
    let source = app_source("src/app/scoped_approval_handoff.rs");
    let outcomes = source
        .split("pub(crate) enum ScopedApprovalAdmission")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    assert!(outcomes.contains("Reusable(PreparedSandboxContinuation)"));
    assert!(outcomes.contains("Waiting(ScopedApprovalRequestSnapshot)"));
    assert_eq!(outcomes.matches('(').count(), 2);
    assert!(source.contains(".create_scoped_process_request(request, persisted)"));
    assert!(!source.contains("create_approval_request"));
    assert!(!source.contains("pub requested_action"));
    assert!(!source.contains("raw_authority"));
    let public_snapshot = source
        .split("struct ScopedApprovalRequestSnapshot")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    assert!(!public_snapshot.contains("input_json"));
}

#[test]
fn handoff_is_idempotent_recomputes_drift_and_denies_elevation_before_insert() {
    let source = app_source("src/app/scoped_approval_handoff.rs");
    let admit = source
        .split("pub(crate) async fn admit")
        .nth(1)
        .unwrap()
        .split("async fn resume_existing")
        .next()
        .unwrap();
    assert!(admit.contains("validate_server_facts(&input)?"));
    assert!(admit.contains("deterministic_request_id(&input)"));
    assert!(
        admit.find("get_scoped_request").unwrap()
            < admit.find("create_scoped_process_request").unwrap()
    );
    assert!(admit.contains("mark_stale_if_possible"));

    let validation = source
        .split("fn validate_server_facts")
        .nth(1)
        .unwrap()
        .split("fn effective_reusable_candidate")
        .next()
        .unwrap();
    assert!(validation.contains("BackendKind::HostElevated"));
    assert!(validation.contains("RiskClass::HostElevation"));
    assert!(validation.contains("sandbox.host_elevation.unavailable_v0200"));
    assert!(validation.contains("ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp"));
    assert!(validation
        .contains("origin == ExecutionOrigin::Acp && input.plan.backend() != BackendKind::Docker"));
    assert!(validation.contains("ProcessOperationKind::OpaqueShell"));
    assert!(validation.contains("input.plan.approval_mode() == ApprovalMode::ApproveOnce"));
    let reusable = source
        .split("fn effective_reusable_candidate")
        .nth(1)
        .unwrap()
        .split("fn deterministic_request_id")
        .next()
        .unwrap();
    assert!(reusable.contains(
        "origin != ExecutionOrigin::LocalInteractive || !input.ingress.allows_reusable()"
    ));
}

#[test]
fn compatibility_projection_is_safe_and_legacy_resolution_is_read_only() {
    let handoff = app_source("src/app/scoped_approval_handoff.rs");
    let projection = handoff
        .split("pub(crate) fn scoped_compatibility_projection")
        .nth(1)
        .unwrap()
        .split("pub(crate) fn with_operator_shell_command")
        .next()
        .unwrap();
    assert!(projection.contains("sandbox_approval: Some(SandboxApprovalProtocolSnapshot"));
    assert!(projection.contains("safety_context: None"));
    assert!(projection.contains("approval_pattern_key: None"));
    assert!(!projection.contains("candidate_grant_scope_json"));
    assert!(!projection.contains("authorization_root"));
    assert!(!projection.contains("environment_names_json"));
    let event_projection = handoff
        .split("pub(crate) fn scoped_approval_required_projection")
        .nth(1)
        .unwrap()
        .split("pub(crate) const fn lifecycle_label")
        .next()
        .unwrap();
    assert!(event_projection.contains("command: None"));
    assert!(event_projection.contains("path: None"));
    assert!(event_projection.contains("workspace_root: None"));

    let task = app_source("src/app/services/task.rs");
    assert!(task.contains("scoped.get_scoped_request(&approval_request_id)"));
    assert!(task.contains("scoped_compatibility_projection(&record)"));
    let query = include_str!("../../zen-agent-runtime-query/src/task.rs");
    assert!(query.contains("latest_approval_status(scoped.as_ref(), &task.task_id)"));
    assert!(task.contains("approval.legacy_authority_read_only_v0200"));
    assert!(task.contains(".decide_with_scope("));
    assert!(!task.contains("selected_scope: ApprovalScope::Session"));
}

#[test]
fn one_handoff_arc_is_threaded_independently_of_executor_readiness() {
    let composition = format!(
        "{}\n{}",
        app_source("src/app/composition.rs"),
        app_source("src/app/composition/services_build.rs")
    );
    let builder = app_source("src/app/runtime_builder.rs");
    assert!(composition.contains("scoped_approval_handoff: Option<Arc<ScopedApprovalHandoff>>"));
    assert!(composition.contains("scoped_approvals: options.scoped_approval_handoff.clone()"));
    let install = builder
        .find("runtime_options.scoped_approval_handoff = Some")
        .unwrap();
    let docker = builder.find("let first_runtime = match").unwrap();
    assert!(
        install < docker,
        "authority handoff must survive Docker bootstrap failure"
    );
}
