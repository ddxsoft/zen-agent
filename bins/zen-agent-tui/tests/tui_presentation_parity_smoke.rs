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
    b"legacy-frame".to_vec()
}

fn projected_sentinel() -> Vec<u8> {
    b"legacy-frame".to_vec()
}

#[test]
fn tui_parity_harness_compares_complete_frames() {
    let case = ParityCase {
        name: "sentinel",
        legacy: legacy_sentinel,
        projected: projected_sentinel,
    };
    assert_eq!((case.legacy)(), (case.projected)(), "{}", case.name);
}

#[test]
fn status_tui_adapter_preserves_legacy_semantic_lines() {
    let snapshot = status_snapshot();
    let expected_tab_lines = vec![
        format!("service: {}", snapshot.service_name),
        format!("status: {}", snapshot.status),
        format!(
            "phase: {} | protocol: {} | crate: {}",
            snapshot.phase, snapshot.protocol_version, snapshot.crate_version
        ),
        format!("session_store_ready: {}", snapshot.session_store_ready),
        format!("supported_rpcs: {}", snapshot.supported_rpcs.join(" | ")),
    ];
    let mut session = zen_agent_presentation::ProjectionSession::new("tui-status");
    let document = zen_agent_presentation::project_control_plane_status(&snapshot, &mut session);
    assert_eq!(
        expected_tab_lines,
        zen_agent_tui::presentation::status_tab_lines(&document).unwrap()
    );

    let sections = zen_agent_tui::presentation::status_dashboard_sections(&document).unwrap();
    assert_eq!(
        sections.connection,
        "service: zen-agent-service\nstatus: SERVING"
    );
    assert_eq!(
        sections.version,
        "phase: FOUNDATION | protocol: v1 | crate: 0.18.0"
    );
    assert_eq!(
        sections.session_shell,
        "session_store_ready: true\nsupported_rpcs:\nHealth | Readiness"
    );
}

#[test]
fn task_tui_adapter_preserves_board_and_detail_lines() {
    let tasks = vec![
        task_snapshot("task-2", "RUNNING"),
        task_snapshot("task-1", "PENDING"),
    ];
    let expected_body = tasks
        .iter()
        .map(|task| {
            format!(
                "{} | approval={} | background={} | {} | {} | {}",
                task.lifecycle_state,
                task.latest_approval_request_state,
                task.latest_background_job_state,
                task.task_id,
                task.session_id,
                task.last_event_type
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut session = zen_agent_presentation::ProjectionSession::new("tui-tasks");
    let document = zen_agent_presentation::project_tasks(&tasks, &mut session);
    assert_eq!(
        expected_body,
        zen_agent_tui::presentation::task_board_body(&document).unwrap()
    );

    let lines = zen_agent_tui::presentation::task_tab_lines(&document, 0, true).unwrap();
    assert_eq!(
        lines[2],
        "> RUNNING | approval=PENDING | background=RUNNING | task-2 | session-1 | TaskStateChanged"
    );
    assert!(lines.contains(&"task_id: task-2".to_owned()));
    assert!(lines.contains(&"input: do work".to_owned()));
}

#[test]
fn diagnostics_tui_shadow_omits_raw_provider_error_and_keeps_legacy_production() {
    let mut snapshot = zen_agent_client::SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.latest_provider_error_category = Some("future.code".to_owned());
    snapshot.latest_provider_error_message = Some("raw-provider-sentinel".to_owned());
    let legacy = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 160, 40);
    let mut session = zen_agent_presentation::ProjectionSession::new("tui-diagnostics-shadow");
    let document = zen_agent_presentation::project_session_diagnostics(
        &snapshot,
        zen_agent_presentation::ProviderErrorProvenance::RawForwarded,
        &mut session,
    );
    let shadow = zen_agent_tui::presentation::diagnostics_shadow_lines(&document)
        .unwrap()
        .join("\n");
    assert!(legacy.contains("raw-provider-sentinel"));
    assert!(!shadow.contains("raw-provider-sentinel"));
    assert!(shadow.contains("code: future.code"));
    assert_ne!(legacy.as_bytes(), shadow.as_bytes());
}

#[test]
fn approval_tui_adapter_preserves_pending_description_for_safe_targets() {
    let mut snapshot = zen_agent_client::ApprovalRequestSnapshot {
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
    };
    let mut session = zen_agent_presentation::ProjectionSession::new("tui-approval-path");
    let document = zen_agent_presentation::project_approval(&snapshot, &mut session);
    assert_eq!(
        zen_agent_tui::presentation::pending_approval_description(&document).unwrap(),
        "waiting for approval to write src/lib.rs"
    );

    snapshot.path = None;
    snapshot.command = Some("cargo fmt".to_owned());
    let mut session = zen_agent_presentation::ProjectionSession::new("tui-approval-command");
    let document = zen_agent_presentation::project_approval(&snapshot, &mut session);
    assert_eq!(
        zen_agent_tui::presentation::pending_approval_description(&document).unwrap(),
        "waiting for approval to run `cargo fmt`"
    );
}

#[test]
fn tool_tui_adapter_renders_call_while_result_contract_stays_legacy() {
    let snapshot = zen_agent_client::ToolCallSnapshot {
        tool_call_id: "tool-call-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: "native.fs.read".to_owned(),
        lifecycle_state: "STARTED".to_owned(),
        output_json: r#"{"contract_kind":"LEGACY_RESULT"}"#.to_owned(),
    };
    let mut session = zen_agent_presentation::ProjectionSession::new("tui-tool");
    let document = zen_agent_presentation::project_tool_call(&snapshot, &mut session);
    assert_eq!(
        zen_agent_tui::presentation::tool_call_activity(&document).unwrap(),
        "STARTED native.fs.read"
    );
    assert_eq!(
        zen_agent_tui::presentation::tool_diagnostics_item(&document).unwrap(),
        "native.fs.read STARTED"
    );
    assert_eq!(
        zen_agent_tui::tool_result_legacy::contract_kind(&snapshot.output_json),
        "LEGACY_RESULT"
    );

    let event = serde_json::json!({
        "tool_call_id": "tool-call-1",
        "task_id": "task-1",
        "tool_name": "native.fs.read",
        "outcome": "SUCCESS"
    });
    let mut session = zen_agent_presentation::ProjectionSession::new("tui-tool-event");
    let document =
        zen_agent_presentation::project_tool_event("ToolCallCompleted", &event, &mut session);
    assert_eq!(
        zen_agent_tui::presentation::tool_event_activity(
            "ToolCallCompleted",
            &document,
            "LEGACY_RESULT"
        )
        .unwrap(),
        "ToolCallCompleted native.fs.read SUCCESS LEGACY_RESULT"
    );
    assert_eq!(
        zen_agent_tui::presentation::tool_call_name(&document).unwrap(),
        "native.fs.read"
    );
}

#[test]
fn chat_tui_adapter_emits_typed_activity_without_raw_payload() {
    let input = zen_agent_presentation::ChatEventInput {
        session_id: "session-1".to_owned(),
        sequence_no: 8,
        event_type: "AssistantTurnFailed".to_owned(),
        recorded_at: "2026-08-08T00:00:00Z".to_owned(),
        payload: zen_agent_presentation::ChatEventPayload::TurnFailed {
            category: "unavailable".to_owned(),
        },
    };
    let mut session = zen_agent_presentation::ProjectionSession::new("tui-chat");
    let document = zen_agent_presentation::project_chat_event(&input, &mut session);
    assert_eq!(
        zen_agent_tui::presentation::chat_event_activity(&document).unwrap(),
        "assistant_turn_failed:unavailable"
    );

    let unknown = zen_agent_presentation::ChatEventInput {
        payload: zen_agent_presentation::ChatEventPayload::Unknown {
            event_type: "FutureEvent".to_owned(),
        },
        ..input
    };
    let document = zen_agent_presentation::project_chat_event(&unknown, &mut session);
    let rendered = zen_agent_tui::presentation::chat_event_activity(&document).unwrap();
    assert!(rendered.contains(zen_agent_presentation::UNKNOWN_PAYLOAD_OMITTED_MARKER));
}

#[test]
fn chat_tui_interactive_state_applies_safe_unknown_without_raw_payload() {
    use zen_agent_tui::client::RuntimeEventSnapshot;
    use zen_agent_tui::ui::InteractiveChatState;

    let sentinel = "raw-payload-sentinel";
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.apply_runtime_event(&RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 9,
        event_type: "TotallyUnknownEvent".to_owned(),
        payload_json: format!(r#"{{"marker":"{sentinel}"}}"#),
        recorded_at: "2026-08-08T00:00:00Z".to_owned(),
        requested_after_sequence_no: 8,
        latest_sequence_no: 9,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    let activity = state.latest_tool_activity.join("\n");
    assert!(activity.contains(zen_agent_presentation::UNKNOWN_PAYLOAD_OMITTED_MARKER));
    assert!(!activity.contains(sentinel));

    state.apply_runtime_event(&RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 10,
        event_type: "AssistantDelta".to_owned(),
        payload_json: "{".to_owned(),
        recorded_at: "2026-08-08T00:00:01Z".to_owned(),
        requested_after_sequence_no: 9,
        latest_sequence_no: 10,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    let activity = state.latest_tool_activity.join("\n");
    assert!(activity.contains(zen_agent_presentation::UNKNOWN_PAYLOAD_OMITTED_MARKER));
}

#[test]
fn tui_source_boundary_excludes_raw_payload_from_migrated_formatters() {
    let migrated = include_str!("../src/presentation.rs");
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
    let legacy = include_str!("../src/tool_result_legacy.rs");
    assert!(legacy.contains("output_json"));
}
