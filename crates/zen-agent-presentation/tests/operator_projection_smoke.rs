use zen_agent_client::snapshots::{
    ApprovalEnvironmentPolicySnapshot, ApprovalMountSnapshot, ApprovalRequestSnapshot,
    ApprovalResourceCeilingsSnapshot, ApprovalScopeSnapshot, ControlPlaneStatusSnapshot,
    ReadinessSnapshot, RemoteRegistrySourceOperatorSnapshot, RemoteRegistryStagedProposalSnapshot,
    SandboxApprovalProtocolSnapshot, SessionDiagnosticsSnapshot, TaskDiagnosticsSnapshot,
    TaskSnapshot, ToolCallSnapshot, TypedApprovalSummarySnapshot,
};
use zen_agent_presentation::{
    project_approval, project_approval_event, project_control_plane_status, project_readiness,
    project_safe_session_diagnostics, project_session_diagnostics, project_task_diagnostics,
    project_tasks, project_tool_call, project_tool_event, project_tool_result_shadow,
    PresentationBlock, ProjectionSession, ProviderErrorProvenance, TOOL_RESULT_MAX_BYTES,
};

fn status_snapshot() -> ControlPlaneStatusSnapshot {
    ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "DEGRADED".to_owned(),
        crate_version: "0.18.0".to_owned(),
        protocol_version: "v1".to_owned(),
        phase: "FOUNDATION".to_owned(),
        session_store_ready: false,
        supported_rpcs: vec!["Health".to_owned(), "Readiness".to_owned()],
        skill_packages: Vec::new(),
        remote_registries: Vec::new(),
        remote_staged_proposals: Vec::new(),
    }
}

#[test]
fn status_projection_preserves_typed_service_state_and_order() {
    let mut session = ProjectionSession::new("status-test");
    let document = project_control_plane_status(&status_snapshot(), &mut session);
    let PresentationBlock::Status(block) = &document.blocks[0] else {
        panic!("expected status block");
    };

    assert_eq!(block.category, "status");
    assert_eq!(block.state, "DEGRADED");
    assert_eq!(block.summary, "zen-agent-service");
    assert_eq!(block.fields[0].key, "service_name");
    assert_eq!(block.fields[1].key, "crate_version");
    assert_eq!(block.fields[5].key, "supported_rpc");
    assert_eq!(block.fields[6].value, "Readiness");
    assert!(block.reason_codes.is_empty());
}

#[test]
fn readiness_projection_keeps_service_state_and_reason_codes_without_recomputation() {
    let mut snapshot = ReadinessSnapshot::for_test_blocked();
    snapshot.overall_state = "service-defined-state".to_owned();
    snapshot.checks[0].reason_code = "readiness.future.reason".to_owned();
    let mut session = ProjectionSession::new("readiness-test");

    let document = project_readiness(&snapshot, &mut session);
    let PresentationBlock::Status(block) = &document.blocks[0] else {
        panic!("expected readiness status block");
    };

    assert_eq!(block.category, "readiness");
    assert_eq!(block.state, "service-defined-state");
    assert_eq!(block.reason_codes, vec!["readiness.future.reason"]);
    assert!(block.fields.iter().any(|field| field.key == "next_action"));
    assert!(document.warnings.is_empty());
}

#[test]
fn repeated_status_snapshot_keeps_identity_and_revision() {
    let snapshot = status_snapshot();
    let mut session = ProjectionSession::new("status-repeat");
    let first = project_control_plane_status(&snapshot, &mut session);
    let second = project_control_plane_status(&snapshot, &mut session);
    let PresentationBlock::Status(first) = &first.blocks[0] else {
        panic!("expected first status block");
    };
    let PresentationBlock::Status(second) = &second.blocks[0] else {
        panic!("expected second status block");
    };
    assert_eq!(first.meta.id, second.meta.id);
    assert_eq!(first.meta.revision, second.meta.revision);
}

#[test]
fn status_projection_keeps_safe_registry_lines_and_omits_credentials() {
    let mut snapshot = status_snapshot();
    snapshot.remote_registries = vec![RemoteRegistrySourceOperatorSnapshot {
        registry_id: "registry-1".to_owned(),
        enabled: true,
        transport: "https".to_owned(),
        credential_ref: Some("credential-secret-sentinel".to_owned()),
        latest_refresh_reason_code: Some("registry.ready".to_owned()),
        latest_refresh_entry_count: 3,
        latest_refresh_blocked_entry_count: 1,
        next_action: Some("none".to_owned()),
        ..RemoteRegistrySourceOperatorSnapshot::default()
    }];
    snapshot.remote_staged_proposals = vec![RemoteRegistryStagedProposalSnapshot {
        proposal_id: "proposal-1".to_owned(),
        registry_id: "registry-1".to_owned(),
        entry_id: "entry-1".to_owned(),
        target_kind: "skill".to_owned(),
        state: "staged".to_owned(),
        redaction_marker: "[redacted]".to_owned(),
        ..RemoteRegistryStagedProposalSnapshot::default()
    }];
    let mut session = ProjectionSession::new("status-registry");

    let document = project_control_plane_status(&snapshot, &mut session);
    let PresentationBlock::Status(block) = &document.blocks[0] else {
        panic!("expected status block");
    };
    let debug = format!("{block:?}");
    assert!(block
        .fields
        .iter()
        .any(|field| field.key == "remote_registry"));
    assert!(block
        .fields
        .iter()
        .any(|field| field.key == "remote_staged_proposal"));
    assert!(!debug.contains("credential-secret-sentinel"));
}

fn task_snapshot(id: &str, state: &str, input: &str) -> TaskSnapshot {
    TaskSnapshot {
        task_id: id.to_owned(),
        session_id: "session-1".to_owned(),
        lifecycle_state: state.to_owned(),
        workspace_id: "workspace-1".to_owned(),
        input_text: input.to_owned(),
        task_event_count: 2,
        last_event_type: "TaskStateChanged".to_owned(),
        latest_approval_request_id: "approval-1".to_owned(),
        latest_approval_request_state: "PENDING".to_owned(),
        latest_background_job_id: "job-1".to_owned(),
        latest_background_job_state: "RUNNING".to_owned(),
    }
}

#[test]
fn task_projection_preserves_service_order_and_task_identity() {
    let tasks = vec![
        task_snapshot("task-2", "RUNNING", "second"),
        task_snapshot("task-1", "PENDING", "first"),
    ];
    let mut session = ProjectionSession::new("tasks-order");
    let document = project_tasks(&tasks, &mut session);
    let blocks = document
        .blocks
        .iter()
        .map(|block| match block {
            PresentationBlock::TaskStatus(task) => task,
            _ => panic!("expected task block"),
        })
        .collect::<Vec<_>>();
    assert_eq!(blocks[0].task_id, "task-2");
    assert_eq!(blocks[1].task_id, "task-1");
    assert_ne!(blocks[0].meta.id, blocks[1].meta.id);
    assert_eq!(blocks[0].fields[0].key, "session_id");
}

#[test]
fn task_projection_does_not_infer_state_from_input_or_event_text() {
    let mut task = task_snapshot("task-1", "FUTURE_STATE", "FAILED retry terminal");
    task.last_event_type = "CompletedLookingText".to_owned();
    let mut session = ProjectionSession::new("tasks-no-inference");
    let document = project_tasks(&[task], &mut session);
    let PresentationBlock::TaskStatus(block) = &document.blocks[0] else {
        panic!("expected task block");
    };
    assert_eq!(block.state, "FUTURE_STATE");
}

#[test]
fn task_projection_redacts_credential_like_input_without_changing_identity() {
    let task = task_snapshot("task-1", "RUNNING", "api_key=secret-sentinel");
    let mut session = ProjectionSession::new("tasks-redaction");
    let document = project_tasks(&[task], &mut session);
    let debug = format!("{document:?}");
    assert!(!debug.contains("secret-sentinel"));
    assert!(debug.contains("REDACTED"));
    let PresentationBlock::TaskStatus(block) = &document.blocks[0] else {
        panic!("expected task block");
    };
    assert_eq!(block.task_id, "task-1");
}

#[test]
fn diagnostics_raw_forwarded_provider_error_is_omitted_but_code_is_preserved() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.session.authorization_root = "C:/absolute/secret-root".into();
    snapshot.latest_provider_error_category = Some("future.provider.code".to_owned());
    snapshot.latest_provider_error_message = Some("provider-raw-sentinel".to_owned());
    snapshot.latest_tool_message = "api_key=credential-sentinel".to_owned();
    let mut session = ProjectionSession::new("diagnostics-raw");

    let document = project_session_diagnostics(
        &snapshot,
        ProviderErrorProvenance::RawForwarded,
        &mut session,
    );
    let debug = format!("{document:?}");
    assert!(!debug.contains("provider-raw-sentinel"));
    assert!(!debug.contains("credential-sentinel"));
    assert!(!debug.contains("absolute/secret-root"));
    let PresentationBlock::Diagnostics(block) = &document.blocks[0] else {
        panic!("expected diagnostics block");
    };
    assert!(block.codes.contains(&"future.provider.code".to_owned()));
    assert!(document.warnings.iter().any(|warning| matches!(
        warning,
        zen_agent_presentation::ProjectionWarning::RestrictedOmitted {
            block_kind: "diagnostics.provider_error"
        }
    )));
}

#[test]
fn diagnostics_safe_provider_error_is_closed_and_raw_detail_is_omitted() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.latest_provider_error_category = Some("timeout".to_owned());
    snapshot.latest_provider_error_message = Some("normalized timeout".to_owned());
    let mut session = ProjectionSession::new("diagnostics-safe");
    let document = project_safe_session_diagnostics(&snapshot, &mut session);
    let PresentationBlock::Diagnostics(block) = &document.blocks[0] else {
        panic!("expected diagnostics block");
    };
    assert!(block
        .fields
        .iter()
        .any(|field| field.key == "provider_error_code" && field.value == "provider.timeout"));
    assert!(!block
        .fields
        .iter()
        .any(|field| field.value == "normalized timeout"));
}

#[test]
fn task_diagnostics_projection_preserves_typed_service_order_only() {
    let snapshot = TaskDiagnosticsSnapshot {
        task: task_snapshot("task-1", "RUNNING", "work"),
        latest_approval: None,
        background_jobs: Vec::new(),
        tool_calls: Vec::new(),
        task_events: Vec::new(),
        channel_prompt_evidence: None,
        draft_follow_up_resume: None,
        latest_failure_chain: "C:/raw/failure/path".to_owned(),
        latest_stuck_reason: "api_key=secret".to_owned(),
        latest_recovery_path: "provider raw payload".to_owned(),
        latest_replay_rebuild_source: "unsafe".to_owned(),
    };
    let mut session = ProjectionSession::new("task-diagnostics");
    let document = project_task_diagnostics(&snapshot, &mut session);
    let debug = format!("{document:?}");
    assert!(!debug.contains("C:/raw/failure/path"));
    assert!(!debug.contains("api_key=secret"));
    let PresentationBlock::Diagnostics(block) = &document.blocks[0] else {
        panic!("expected diagnostics block");
    };
    assert_eq!(block.fields[0].key, "task_id");
    assert_eq!(block.fields[1].key, "task_state");
}

fn approval_snapshot() -> ApprovalRequestSnapshot {
    ApprovalRequestSnapshot {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        requested_action: "native.fs.write".to_owned(),
        reason: "policy".to_owned(),
        resolution_note: String::new(),
        command: Some("cargo fmt".to_owned()),
        path: Some("src/lib.rs".to_owned()),
        workspace_root: Some("E:/work".to_owned()),
        authorization_root: Some("E:/work".to_owned()),
        working_directory: Some("E:/work".to_owned()),
        sandbox_profile_name: "WORKSPACE_WRITE".to_owned(),
        estimated_tool_units: 1,
        risk_reason: "writes file".to_owned(),
        pattern_key: "native.fs.write".to_owned(),
        operator_explanation: "file write requires approval".to_owned(),
        remembered_decision_state: String::new(),
        sandbox_approval: None,
    }
}

fn typed_summary(
    action: &str,
    expires_at: &str,
    memory_bytes: u64,
) -> TypedApprovalSummarySnapshot {
    TypedApprovalSummarySnapshot {
        safe_action: action.to_owned(),
        target: "sandbox-workspace".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        operation_family: "snapshot-test".to_owned(),
        risks: vec!["process_execute".to_owned()],
        policy_revision: "policy-v1".to_owned(),
        backend: "docker".to_owned(),
        bounded_attestation: "sha256:aaaaaaaa".to_owned(),
        resource_identity_changed: false,
        mounts: vec![ApprovalMountSnapshot {
            target: "workspace".to_owned(),
            access: "read_only".to_owned(),
        }],
        network_mode: "none".to_owned(),
        environment_policy: Some(ApprovalEnvironmentPolicySnapshot {
            name: "empty".to_owned(),
            digest: "sha256:bbbbbbbb".to_owned(),
        }),
        resource_ceilings: Some(ApprovalResourceCeilingsSnapshot {
            memory_bytes,
            cpu_millis: 500,
            process_count: 8,
            timeout_millis: 30_000,
        }),
        expires_at: expires_at.to_owned(),
        execution_state: "pending".to_owned(),
        breaker_state: "closed".to_owned(),
        fixed_program: None,
    }
}

#[test]
fn typed_shell_approval_shows_the_saved_command() {
    let mut snapshot = approval_snapshot();
    snapshot.requested_action = "native.shell.run".to_owned();
    snapshot.command = Some("python3 guess_number.py".to_owned());
    snapshot.sandbox_approval = Some(SandboxApprovalProtocolSnapshot {
        execution_summary: Some(typed_summary(
            "native.shell.run",
            "2026-09-16T10:00:00Z",
            67_108_864,
        )),
        reusable_scope_summary: None,
        legal_scopes: vec![ApprovalScopeSnapshot::Once],
        requested_scope: ApprovalScopeSnapshot::Once,
        effective_scope: ApprovalScopeSnapshot::Unspecified,
        origin: "local_interactive".to_owned(),
        sandbox_readiness: None,
    });
    let mut session = ProjectionSession::new("typed-shell-approval");
    let document = project_approval(&snapshot, &mut session);
    let PresentationBlock::Approval(block) = &document.blocks[0] else {
        panic!("approval block");
    };
    assert!(block
        .fields
        .iter()
        .any(|field| field.key == "command" && field.value == "python3 guess_number.py"));
}

#[test]
fn typed_approval_projection_orders_exact_and_reusable_safe_fields_without_raw_payloads() {
    let mut snapshot = approval_snapshot();
    snapshot.requested_action = r#"{"input_json":{"token":"secret-sentinel"}}"#.to_owned();
    snapshot.command = Some("C:/host/private/tool.exe --token secret-sentinel".to_owned());
    snapshot.path = Some("C:/host/private/output.txt".to_owned());
    snapshot.sandbox_approval = Some(SandboxApprovalProtocolSnapshot {
        execution_summary: Some(typed_summary(
            "run constrained snapshot test",
            "2026-09-16T10:00:00Z",
            67_108_864,
        )),
        reusable_scope_summary: Some(typed_summary(
            "reuse constrained snapshot test envelope",
            "2026-09-16T18:00:00Z",
            134_217_728,
        )),
        legal_scopes: vec![
            ApprovalScopeSnapshot::Once,
            ApprovalScopeSnapshot::ExactRule,
        ],
        requested_scope: ApprovalScopeSnapshot::Once,
        effective_scope: ApprovalScopeSnapshot::Unspecified,
        origin: "local_interactive".to_owned(),
        sandbox_readiness: None,
    });

    let mut session = ProjectionSession::new("typed-approval");
    let document = project_approval(&snapshot, &mut session);
    let PresentationBlock::Approval(block) = &document.blocks[0] else {
        panic!("expected approval block");
    };
    let keys = block
        .fields
        .iter()
        .map(|field| field.key)
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        vec![
            "action",
            "target",
            "workspace",
            "operation_family",
            "risks",
            "policy_revision",
            "expires_at",
            "backend",
            "attestation",
            "resource_identity_changed",
            "mounts",
            "network",
            "environment_policy",
            "resource_ceilings",
            "requested_scope",
            "legal_scopes",
            "reusable_scope",
            "reusable_expires_at",
            "reusable_resource_ceilings",
        ]
    );
    assert!(block.summary.contains("run constrained snapshot test"));
    assert!(block
        .fields
        .iter()
        .any(|field| field.key == "reusable_scope" && field.value.contains("envelope")));
    let debug = format!("{document:?}");
    assert!(!debug.contains("secret-sentinel"));
    assert!(!debug.contains("C:/host/private"));
}

#[test]
fn absent_or_unknown_typed_scope_is_restricted_and_does_not_offer_reuse() {
    let mut snapshot = approval_snapshot();
    snapshot.requested_action.clear();
    snapshot.command = None;
    snapshot.path = None;
    snapshot.sandbox_approval = Some(SandboxApprovalProtocolSnapshot {
        execution_summary: None,
        reusable_scope_summary: None,
        legal_scopes: vec![ApprovalScopeSnapshot::Unknown(77)],
        requested_scope: ApprovalScopeSnapshot::Unknown(78),
        effective_scope: ApprovalScopeSnapshot::Unspecified,
        origin: "unknown".to_owned(),
        sandbox_readiness: None,
    });

    let mut session = ProjectionSession::new("unknown-approval");
    let document = project_approval(&snapshot, &mut session);
    let PresentationBlock::Approval(block) = &document.blocks[0] else {
        panic!("expected approval block");
    };
    assert!(block.summary.contains("restricted/unknown"));
    assert!(!block
        .fields
        .iter()
        .any(|field| field.key == "reusable_scope"));
    assert!(!document.warnings.is_empty());
}

#[test]
fn approval_projection_has_stable_digest_state_and_minimal_safe_summary() {
    let snapshot = approval_snapshot();
    let mut session = ProjectionSession::new("approval-safe");
    let first = project_approval(&snapshot, &mut session);
    let second = project_approval(&snapshot, &mut session);
    let PresentationBlock::Approval(first) = &first.blocks[0] else {
        panic!("expected approval block");
    };
    let PresentationBlock::Approval(second) = &second.blocks[0] else {
        panic!("expected approval block");
    };
    assert_eq!(first.request_digest, second.request_digest);
    assert_ne!(first.request_digest, snapshot.approval_request_id);
    assert_eq!(first.state, "PENDING");
    assert!(first.summary.contains("target=cargo fmt"));
    assert_eq!(first.reason_code.as_deref(), Some("writes file"));
    assert!(first
        .fields
        .iter()
        .any(|field| field.key == "target_kind" && field.value == "command"));
}

#[test]
fn approval_projection_omits_credentials_outside_paths_and_remembered_intent() {
    let mut snapshot = approval_snapshot();
    snapshot.command = Some("curl -H 'Authorization: Bearer secret-sentinel'".to_owned());
    snapshot.path = Some("C:/outside/private.txt".to_owned());
    snapshot.remembered_decision_state = "APPROVE_ALWAYS".to_owned();
    snapshot.operator_explanation = "provider-payload-sentinel".to_owned();
    let mut session = ProjectionSession::new("approval-restricted");
    let document = project_approval(&snapshot, &mut session);
    let debug = format!("{document:?}");
    assert!(!debug.contains("secret-sentinel"));
    assert!(!debug.contains("C:/outside/private.txt"));
    assert!(!debug.contains("APPROVE_ALWAYS"));
    assert!(!debug.contains("provider-payload-sentinel"));
    assert!(document.warnings.iter().any(|warning| matches!(
        warning,
        zen_agent_presentation::ProjectionWarning::RestrictedOmitted {
            block_kind: "approval"
        }
    )));
}

#[test]
fn shell_approval_hides_secret_named_environment_variables() {
    let mut snapshot = approval_snapshot();
    snapshot.requested_action = "native.shell.run".to_owned();
    snapshot.command = Some("echo MY_SECRET_TOKEN=abc".to_owned());
    let mut session = ProjectionSession::new("shell-approval-secret");
    let document = project_approval(&snapshot, &mut session);
    assert!(!format!("{document:?}").contains("MY_SECRET_TOKEN=abc"));
}

#[test]
fn approval_event_projection_uses_only_allowlisted_request_fields() {
    let value = serde_json::json!({
        "approval_request_id": "approval-1",
        "task_id": "task-1",
        "requested_action": "native.fs.write",
        "path": "src/lib.rs",
        "sandbox_profile_name": "WORKSPACE_WRITE",
        "estimated_tool_units": 1,
        "risk_reason": "writes file",
        "credential": "secret-sentinel",
        "operator_explanation": "provider-payload-sentinel"
    });
    let mut session = ProjectionSession::new("approval-event");
    let document = project_approval_event(&value, &mut session);
    let debug = format!("{document:?}");
    assert!(debug.contains("src/lib.rs"));
    assert!(!debug.contains("secret-sentinel"));
    assert!(!debug.contains("provider-payload-sentinel"));
}

fn tool_snapshot(name: &str, state: &str, output: &str) -> ToolCallSnapshot {
    ToolCallSnapshot {
        tool_call_id: "tool-call-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: name.to_owned(),
        lifecycle_state: state.to_owned(),
        output_json: output.to_owned(),
    }
}

#[test]
fn tool_call_projection_preserves_allowlisted_name_and_service_state() {
    for state in [
        "REQUESTED",
        "STARTED",
        "COMPLETED",
        "FAILED",
        "FUTURE_STATE",
    ] {
        let snapshot = tool_snapshot("native.fs.read", state, "provider-raw-output");
        let mut session = ProjectionSession::new(format!("tool-{state}"));
        let document = project_tool_call(&snapshot, &mut session);
        let PresentationBlock::ToolCall(block) = &document.blocks[0] else {
            panic!("expected tool call block");
        };
        assert_eq!(block.tool_name, "native.fs.read");
        assert_eq!(block.state, state);
        assert!(!format!("{document:?}").contains("provider-raw-output"));
    }
}

#[test]
fn tool_call_projection_omits_credential_like_name() {
    let snapshot = tool_snapshot("api_key=secret-sentinel", "REQUESTED", "");
    let mut session = ProjectionSession::new("tool-restricted");
    let document = project_tool_call(&snapshot, &mut session);
    let debug = format!("{document:?}");
    assert!(!debug.contains("secret-sentinel"));
    assert!(debug.contains("REDACTED"));
}

#[test]
fn tool_result_shadow_bounds_text_and_never_becomes_tool_call_summary() {
    let output = "x".repeat(TOOL_RESULT_MAX_BYTES + 1);
    let snapshot = tool_snapshot("native.fs.read", "COMPLETED", &output);
    let mut session = ProjectionSession::new("tool-result-bound");
    let document = project_tool_result_shadow(&snapshot, &mut session);
    let PresentationBlock::ToolResult(block) = &document.blocks[0] else {
        panic!("expected tool result block");
    };
    assert!(block.truncated);
    assert_eq!(block.original_bytes, TOOL_RESULT_MAX_BYTES + 1);
    assert!(block.text.len() <= TOOL_RESULT_MAX_BYTES);
}

#[test]
fn tool_result_shadow_omits_credential_payload() {
    let snapshot = tool_snapshot(
        "native.fs.read",
        "COMPLETED",
        r#"{"api_key":"secret-sentinel"}"#,
    );
    let mut session = ProjectionSession::new("tool-result-secret");
    let document = project_tool_result_shadow(&snapshot, &mut session);
    let debug = format!("{document:?}");
    assert!(!debug.contains("secret-sentinel"));
    assert!(debug.contains("REDACTED"));
}

#[test]
fn tool_event_projection_classifies_state_without_copying_result_payload() {
    let value = serde_json::json!({
        "tool_call_id": "tool-call-1",
        "task_id": "task-1",
        "tool_name": "native.fs.read",
        "outcome": "SUCCESS",
        "output_json": "{\"credential\":\"secret-sentinel\"}"
    });
    let mut session = ProjectionSession::new("tool-event");
    let document = project_tool_event("ToolCallCompleted", &value, &mut session);
    let PresentationBlock::ToolCall(block) = &document.blocks[0] else {
        panic!("expected tool call block");
    };
    assert_eq!(block.state, "COMPLETED");
    assert_eq!(block.summary, "native.fs.read SUCCESS");
    assert!(!format!("{document:?}").contains("secret-sentinel"));
}

fn daily_usage_fixture() -> zen_agent_client::SessionSkillUsageSnapshot {
    use zen_agent_client::*;
    SessionSkillUsageSnapshot {
        session_id: "session".into(),
        revision: Some(3),
        daily_use_ui_enabled: true,
        catalog_available: true,
        selection_available: true,
        sources_available: true,
        evidence_available: true,
        last_turn_id: Some("root".into()),
        items: vec![SkillUsageItemSnapshot {
            skill_name: "skill.demo".into(),
            display_name: "demo".into(),
            purpose: "Bearer SECRET_TOKEN".into(),
            admission: SkillUsageAdmission::Ready,
            selection: SkillUsageSelection::Current,
            last_turn: SkillUsageLastTurn::Skipped,
            last_turn_reason_codes: vec!["skill.attachment.context_budget".into()],
            sources: vec![SkillUsageSourceSnapshot {
                kind: SkillUsageSourceKind::Lifecycle,
                scope: SkillUsageSourceScope::Global,
                stable_name: "skill.demo".into(),
                version_id: Some("version".into()),
                effective: true,
            }],
            reason_codes: vec![],
            missing_requirement_names: vec![],
            primary_action: SkillUsageAction::Remove,
            removal_available: true,
            capabilities: zen_agent_client::SkillActionCapabilities {
                can_remove: true,
                primary_action: SkillUsageAction::Remove,
                ..Default::default()
            },
            reasons: vec![],
            truncated: false,
            omitted_count: 0,
        }],
        next_page_token: Some("next-page".into()),
        generated_at_unix_secs: 0,
        truncated: true,
        omitted_count: 1,
    }
}
#[test]
fn daily_usage_preserves_selection_turn_scope_and_all_closed_states() {
    use zen_agent_client::*;
    use zen_agent_presentation::*;
    let mut usage = daily_usage_fixture();
    let mut projection = ProjectionSession::new("usage");
    let rendered = format_skill_operator_document(&project_skill_usage(&usage, &mut projection));
    assert!(rendered.contains("selected for this session"));
    assert!(rendered.contains("skipped in latest turn"));
    assert!(rendered.contains("global activation (global)"));
    assert!(rendered.contains("context_budget"));
    assert!(rendered.contains("next-page"));
    assert!(rendered.contains("omitted_count"));
    assert!(!rendered.contains("SECRET_TOKEN"));
    for turn in [
        SkillUsageLastTurn::NoTurn,
        SkillUsageLastTurn::Waiting,
        SkillUsageLastTurn::Used,
        SkillUsageLastTurn::Skipped,
        SkillUsageLastTurn::NoRecord,
        SkillUsageLastTurn::Unavailable,
    ] {
        for selection in [
            SkillUsageSelection::None,
            SkillUsageSelection::Current,
            SkillUsageSelection::Stale,
            SkillUsageSelection::Unavailable,
        ] {
            usage.items[0].last_turn = turn;
            usage.items[0].selection = selection;
            let doc = project_skill_usage(&usage, &mut projection);
            let PresentationBlock::Status(block) = &doc.blocks[1] else {
                panic!("usage row");
            };
            assert!(block
                .fields
                .iter()
                .any(|field| field.key == "last_turn" && field.value == turn.as_str()));
            assert!(block
                .fields
                .iter()
                .any(|field| field.key == "selection" && field.value == selection.as_str()));
            if turn == SkillUsageLastTurn::Unavailable {
                assert!(block.summary.contains("evidence unavailable"));
                assert!(!block.summary.contains("no recorded use"));
            }
        }
    }
    for admission in [
        SkillUsageAdmission::Ready,
        SkillUsageAdmission::Warn,
        SkillUsageAdmission::Disabled,
        SkillUsageAdmission::Blocked,
        SkillUsageAdmission::SetupRequired,
        SkillUsageAdmission::Fallback,
        SkillUsageAdmission::Unavailable,
    ] {
        usage.items[0].admission = admission;
        let doc = project_skill_usage(&usage, &mut projection);
        let PresentationBlock::Status(block) = &doc.blocks[1] else {
            panic!("usage row");
        };
        assert_eq!(block.state, admission.as_str());
    }
    usage.items[0].selection = SkillUsageSelection::None;
    usage.items[0].primary_action = SkillUsageAction::ManageLifecycle;
    let rendered = format_skill_operator_document(&project_skill_usage(&usage, &mut projection));
    assert!(rendered.contains("manage_lifecycle"));
    assert!(rendered.contains("global activation"));
    assert!(!rendered.contains("primary_action: remove"));
    usage.daily_use_ui_enabled = false;
    let rendered = format_skill_operator_document(&project_skill_usage(&usage, &mut projection));
    assert!(rendered.contains("primary_action: none"));
}
#[test]
fn daily_review_projects_only_redacted_metadata_and_scope() {
    use zen_agent_client::*;
    use zen_agent_presentation::*;
    let review = SkillUseReviewSnapshot {
        session_id: "session".into(),
        skill_name: "skill.demo".into(),
        expected_revision: 0,
        outcome: SkillUseOutcome::ConfirmationRequired,
        proposal_id: Some("proposal".into()),
        expires_at_unix_secs: Some(100),
        purpose: "Safe review".into(),
        source: "C:/private/SKILL.md".into(),
        version: Some("1.0.0".into()),
        content_identity_digest: Some("sha256:hidden".into()),
        warnings: vec!["Bearer SECRET_TOKEN".into()],
        missing_requirement_names: vec!["PATH".into()],
        reason_codes: vec!["skill.preview.ready".into()],
        primary_action: SkillUsageAction::Confirm,
        capabilities: zen_agent_client::SkillActionCapabilities {
            can_confirm: true,
            primary_action: SkillUsageAction::Confirm,
            ..Default::default()
        },
        reasons: vec![],
        truncated: true,
        omitted_count: 2,
    };
    let mut projection = ProjectionSession::new("review");
    let rendered =
        format_skill_operator_document(&project_skill_use_review(&review, &mut projection));
    assert!(rendered.contains("1.0.0"));
    assert!(rendered.contains("next submitted turn"));
    assert!(rendered.contains("warning"));
    assert!(rendered.contains("PATH"));
    assert!(!rendered.contains("C:/private"));
    assert!(!rendered.contains("SECRET_TOKEN"));
    assert!(!rendered.contains("sha256:hidden"));
    let safe = serde_json::to_string(&operator_safe_skill_review(&review)).unwrap();
    assert!(!safe.contains("C:/private"));
    assert!(!safe.contains("SECRET_TOKEN"));
}

#[test]
fn daily_usage_json_redacts_source_metadata() {
    let mut usage = daily_usage_fixture();
    usage.items[0].sources[0].stable_name = "C:/private/source".into();
    usage.items[0].sources[0].version_id = Some("Bearer SOURCE_SECRET".into());
    let safe = zen_agent_presentation::operator_safe_skill_usage(&usage);
    let json = serde_json::to_string(&safe).unwrap();
    assert!(!json.contains("C:/private"));
    assert!(!json.contains("SOURCE_SECRET"));
    assert_eq!(safe.items[0].selection, usage.items[0].selection);
    assert_eq!(
        safe.items[0].sources[0].scope,
        usage.items[0].sources[0].scope
    );
    assert_eq!(
        safe.items[0].sources[0].effective,
        usage.items[0].sources[0].effective
    );
}
