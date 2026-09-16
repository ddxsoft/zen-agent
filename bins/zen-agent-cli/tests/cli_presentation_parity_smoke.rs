struct ParityCase {
    name: &'static str,
    legacy: fn() -> Vec<u8>,
    projected: fn() -> Vec<u8>,
}

fn status_snapshot() -> zen_agent_client::ControlPlaneStatusSnapshot {
    zen_agent_client::ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "SERVING".to_owned(),
        crate_version: "0.18.0".to_owned(),
        protocol_version: "v1".to_owned(),
        phase: "FOUNDATION".to_owned(),
        session_store_ready: true,
        supported_rpcs: vec!["Health".to_owned(), "Readiness".to_owned()],
        skill_packages: Vec::new(),
        remote_registries: Vec::new(),
        remote_staged_proposals: Vec::new(),
    }
}

fn legacy_format_readiness(snapshot: &zen_agent_client::ReadinessSnapshot) -> String {
    let mut lines = vec![
        format!("readiness: {}", snapshot.overall_state),
        format!(
            "summary: ready={} warning={} blocked={}",
            snapshot.summary.ready_count,
            snapshot.summary.warning_count,
            snapshot.summary.blocked_count
        ),
        format!("side_effects: {}", snapshot.side_effects),
    ];
    for check in snapshot
        .checks
        .iter()
        .filter(|check| check.state == "warning" || check.state == "blocked")
    {
        lines.push(format!(
            "{} {} {}: {}",
            check.state, check.check_id, check.reason_code, check.message
        ));
    }
    if !snapshot.next_actions.is_empty() {
        lines.push("next_actions:".to_owned());
        lines.extend(
            snapshot
                .next_actions
                .iter()
                .map(|action| format!("- {action}")),
        );
    }
    lines.join("\n") + "\n"
}

fn task_snapshot(id: &str, state: &str) -> zen_agent_client::TaskSnapshot {
    zen_agent_client::TaskSnapshot {
        task_id: id.to_owned(),
        session_id: "session-1".to_owned(),
        lifecycle_state: state.to_owned(),
        workspace_id: "workspace-1".to_owned(),
        input_text: "do work".to_owned(),
        task_event_count: 2,
        last_event_type: "TaskStateChanged".to_owned(),
        latest_approval_request_id: "approval-1".to_owned(),
        latest_approval_request_state: "PENDING".to_owned(),
        latest_background_job_id: "job-1".to_owned(),
        latest_background_job_state: "RUNNING".to_owned(),
    }
}

fn legacy_sentinel() -> Vec<u8> {
    b"legacy".to_vec()
}

fn projected_sentinel() -> Vec<u8> {
    b"legacy".to_vec()
}

#[test]
fn cli_parity_harness_compares_complete_bytes() {
    let case = ParityCase {
        name: "sentinel",
        legacy: legacy_sentinel,
        projected: projected_sentinel,
    };
    assert_eq!((case.legacy)(), (case.projected)(), "{}", case.name);
}

#[test]
fn status_cli_adapter_is_byte_identical_to_legacy_formatter() {
    let snapshot = status_snapshot();
    let legacy = format!(
        concat!(
            "service: {service}\n",
            "status: {status}\n",
            "phase: {phase}\n",
            "protocol: {protocol}\n",
            "crate_version: {crate_version}\n",
            "session_store_ready: {session_store_ready}\n",
            "supported_rpcs: {supported_rpcs}\n"
        ),
        service = snapshot.service_name,
        status = snapshot.status,
        phase = snapshot.phase,
        protocol = snapshot.protocol_version,
        crate_version = snapshot.crate_version,
        session_store_ready = snapshot.session_store_ready,
        supported_rpcs = snapshot.supported_rpcs.join(","),
    );
    let mut session = zen_agent_presentation::ProjectionSession::new("cli-status");
    let document = zen_agent_presentation::project_control_plane_status(&snapshot, &mut session);
    let projected =
        zen_agent_cli::output::presentation::format_control_plane_status(&document).unwrap();
    assert_eq!(legacy.as_bytes(), projected.as_bytes());
}

#[test]
fn readiness_cli_adapter_is_byte_identical_to_legacy_formatter() {
    let snapshot = zen_agent_client::ReadinessSnapshot::for_test_blocked();
    let legacy = legacy_format_readiness(&snapshot);
    let mut session = zen_agent_presentation::ProjectionSession::new("cli-readiness");
    let document = zen_agent_presentation::project_readiness(&snapshot, &mut session);
    let projected = zen_agent_cli::output::presentation::format_readiness(&document).unwrap();
    assert_eq!(legacy.as_bytes(), projected.as_bytes());
}

#[test]
fn task_cli_adapter_is_byte_identical_to_legacy_formatter() {
    let tasks = vec![
        task_snapshot("task-2", "RUNNING"),
        task_snapshot("task-1", "PENDING"),
    ];
    let legacy = tasks
        .iter()
        .map(|task| {
            format!(
                "task_id: {}\nsession_id: {}\nstate: {}\ninput: {}\nlatest_approval_request_state: {}\nlatest_background_job_state: {}",
                task.task_id,
                task.session_id,
                task.lifecycle_state,
                task.input_text,
                task.latest_approval_request_state,
                task.latest_background_job_state
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut session = zen_agent_presentation::ProjectionSession::new("cli-tasks");
    let document = zen_agent_presentation::project_tasks(&tasks, &mut session);
    let projected = zen_agent_cli::output::presentation::format_tasks(&document).unwrap();
    assert_eq!(legacy.as_bytes(), projected.as_bytes());
}

#[test]
fn diagnostics_cli_shadow_omits_raw_provider_error_and_keeps_legacy_production() {
    let mut snapshot = zen_agent_client::SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.latest_provider_error_category = Some("future.code".to_owned());
    snapshot.latest_provider_error_message = Some("raw-provider-sentinel".to_owned());
    let legacy = zen_agent_cli::output::format_diagnostics(&snapshot);
    let mut session = zen_agent_presentation::ProjectionSession::new("cli-diagnostics-shadow");
    let document = zen_agent_presentation::project_session_diagnostics(
        &snapshot,
        zen_agent_presentation::ProviderErrorProvenance::RawForwarded,
        &mut session,
    );
    let shadow = zen_agent_cli::output::presentation::format_diagnostics_shadow(&document).unwrap();
    assert!(legacy.contains("raw-provider-sentinel"));
    assert!(!shadow.contains("raw-provider-sentinel"));
    assert!(shadow.contains("code: future.code"));
    assert_ne!(legacy.as_bytes(), shadow.as_bytes());
}

#[test]
fn approval_cli_adapter_renders_only_digest_state_and_safe_summary() {
    let snapshot = zen_agent_client::ApprovalRequestSnapshot {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        requested_action: "native.fs.write".to_owned(),
        reason: "policy".to_owned(),
        resolution_note: String::new(),
        command: None,
        path: Some("src/lib.rs".to_owned()),
        workspace_root: Some("E:/work".to_owned()),
        authorization_root: Some("E:/work".to_owned()),
        working_directory: Some("E:/work".to_owned()),
        sandbox_profile_name: "WORKSPACE_WRITE".to_owned(),
        estimated_tool_units: 1,
        risk_reason: "writes file".to_owned(),
        pattern_key: "native.fs.write".to_owned(),
        operator_explanation: "file write".to_owned(),
        remembered_decision_state: String::new(),
        sandbox_approval: None,
    };
    let mut session = zen_agent_presentation::ProjectionSession::new("cli-approval");
    let document = zen_agent_presentation::project_approval(&snapshot, &mut session);
    let rendered = zen_agent_cli::output::presentation::format_approval(&document).unwrap();
    assert!(rendered.starts_with("approval_digest: "));
    assert!(
        rendered.contains("\nstate: PENDING\nsummary: action=native.fs.write | target=src/lib.rs")
    );
    assert!(!rendered.contains("approval-1"));
}

#[test]
fn tool_cli_adapter_renders_call_and_bounded_projected_result() {
    let snapshot = zen_agent_client::ToolCallSnapshot {
        tool_call_id: "tool-call-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: "native.fs.read".to_owned(),
        lifecycle_state: "REQUESTED".to_owned(),
        output_json: r#"{"result":"safe-result"}"#.to_owned(),
    };
    let mut session = zen_agent_presentation::ProjectionSession::new("cli-tool");
    let document = zen_agent_presentation::project_tool_call(&snapshot, &mut session);
    assert_eq!(
        zen_agent_cli::output::presentation::format_tool_call(&document).unwrap(),
        "tool: native.fs.read\nstate: REQUESTED\nsummary: native.fs.read REQUESTED"
    );
    assert_eq!(
        zen_agent_cli::output::presentation::format_tool_call_list_item(&document).unwrap(),
        "- native.fs.read REQUESTED"
    );
    let completion = zen_agent_client::RuntimeToolCompletionSnapshot {
        tool_call_id: snapshot.tool_call_id.clone(),
        task_id: snapshot.task_id.clone(),
        tool_name: snapshot.tool_name.clone(),
        outcome: snapshot.lifecycle_state.clone(),
        output_text: snapshot.output_json.clone(),
    };
    let document =
        zen_agent_presentation::project_runtime_tool_completion(&completion, &mut session);
    assert_eq!(
        zen_agent_cli::output::presentation::format_tool_result(&document).unwrap(),
        snapshot.output_json
    );
}

#[test]
fn chat_cli_adapter_preserves_safe_delta_bytes_and_rejects_raw_unknown_fallback() {
    let event = zen_agent_cli::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: "AssistantDelta".to_owned(),
        payload_json: r#"{"delta_text":"hello-delta"}"#.to_owned(),
        recorded_at: "2026-08-08T00:00:00Z".to_owned(),
        requested_after_sequence_no: 6,
        latest_sequence_no: 7,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    };
    let input = zen_agent_presentation::ChatEventInput {
        session_id: event.session_id.clone(),
        sequence_no: event.sequence_no,
        event_type: event.event_type.clone(),
        recorded_at: event.recorded_at.clone(),
        payload: zen_agent_presentation::ChatEventPayload::AssistantDelta {
            stream_id: "turn-1".to_owned(),
            accumulated_text: "hello-delta".to_owned(),
        },
    };
    let mut session = zen_agent_presentation::ProjectionSession::new("cli-chat");
    let document = zen_agent_presentation::project_chat_event(&input, &mut session);
    assert_eq!(
        zen_agent_cli::output::presentation::format_chat_runtime_event_line(&event, &document)
            .unwrap(),
        zen_agent_cli::format_runtime_event_line(&event)
    );

    let sentinel = "ZEN_NONSECRET_PAYLOAD_SENTINEL_v0_18_0";
    let mut unknown_event = event;
    unknown_event.event_type = "TotallyUnknownEvent".to_owned();
    unknown_event.payload_json = format!(r#"{{"sentinel":"{sentinel}"}}"#);
    let unknown_input = zen_agent_presentation::ChatEventInput {
        session_id: unknown_event.session_id.clone(),
        sequence_no: unknown_event.sequence_no,
        event_type: unknown_event.event_type.clone(),
        recorded_at: unknown_event.recorded_at.clone(),
        payload: zen_agent_presentation::ChatEventPayload::Unknown {
            event_type: unknown_event.event_type.clone(),
        },
    };
    let document = zen_agent_presentation::project_chat_event(&unknown_input, &mut session);
    let safe = zen_agent_cli::output::presentation::format_chat_runtime_event_line(
        &unknown_event,
        &document,
    )
    .unwrap();
    assert!(!safe.contains(sentinel));
    assert_eq!(
        safe,
        zen_agent_cli::format_runtime_event_line(&unknown_event)
    );
}

#[test]
fn cli_source_boundary_excludes_raw_payload_from_migrated_formatters() {
    let migrated = include_str!("../src/output/presentation.rs");
    for forbidden in [
        "payload_json",
        "output_json",
        "latest_provider_error_message",
        "serde_json::from_str",
    ] {
        assert!(
            !migrated.contains(forbidden),
            "forbidden token: {forbidden}"
        );
    }
    let json = include_str!("../src/output/json.rs");
    assert!(!json.contains("zen_agent_presentation"));
    assert!(!json.contains("PresentationDocument"));
    assert!(!json.contains("PresentationBlock"));
    let output_mod = include_str!("../src/output/mod.rs");
    assert!(!output_mod.contains("tool_result_legacy"));
    assert!(!output_mod.contains("event.payload_json.clone()"));
}
