use zen_agent_client::snapshots::{
    ApprovalRequestSnapshot, BudgetUsageSnapshot, ChatWorkflowSnapshot, RuntimeEventSnapshot,
    SessionSnapshot, SessionTranscriptSnapshot,
};

#[test]
fn tui_chat_workflow_snapshot_is_public_shared_type() {
    let snapshot = ChatWorkflowSnapshot {
        session: SessionSnapshot {
            session_id: "session-1".to_owned(),
            lifecycle_state: "ACTIVE".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            runtime_event_count: 0,
            last_event_type: String::new(),
            authorization_root: std::path::PathBuf::new(),
            working_directory: std::path::PathBuf::new(),
        },
        transcript: SessionTranscriptSnapshot {
            session_id: "session-1".to_owned(),
            items: vec![],
            runtime_event_count: 0,
            last_event_type: String::new(),
        },
        latest_task: None,
        latest_approval: None::<ApprovalRequestSnapshot>,
        budget_usage: BudgetUsageSnapshot {
            session_id: "session-1".to_owned(),
            consumed_tool_units: 0,
            max_tool_units: 0,
        },
        runtime_events: vec![RuntimeEventSnapshot {
            session_id: "session-1".to_owned(),
            sequence_no: 1,
            event_type: "SessionStarted".to_owned(),
            payload_json: "{}".to_owned(),
            recorded_at: "2026-07-08T00:00:00Z".to_owned(),
            requested_after_sequence_no: 0,
            latest_sequence_no: 1,
            replay_kind: "delta".to_owned(),
            stream_terminal: false,
        }],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: vec![],
        memory_write_state: None,
        recovery_projection_state: None,
        latest_compression_summary: None,
        latest_provider_error_category: None,
        latest_provider_error_message: None,
        latest_provider_error_provider: None,
        latest_provider_error_model: None,
        latest_provider_error_note: None,
        active_provider: None,
        active_model: None,
        active_streaming_state: None,
        active_streaming_unsupported_reason: None,
        active_tool_calls_state: None,
        active_tool_calls_unsupported_reason: None,
        active_max_context_units: None,
        latest_tool_name: String::new(),
        latest_tool_outcome: String::new(),
        latest_tool_contract_kind: String::new(),
        latest_tool_not_executed: false,
        latest_tool_message: String::new(),
        latest_failure_chain: None,
        latest_stuck_reason: None,
        latest_recovery_path: None,
        latest_replay_rebuild_source: None,
        profile_context_state: None,
        profile_context_count: None,
    };

    assert_eq!(snapshot.session.session_id, "session-1");
    assert_eq!(snapshot.runtime_events.len(), 1);
}

#[test]
fn tui_compat_function_names_are_exported() {
    let _ = zen_agent_client::tui::fetch_tasks_snapshot;
    let _ = zen_agent_client::tui::fetch_provider_status;
    let _ = zen_agent_client::tui::fetch_chat_workflow_snapshot;
    let _ = zen_agent_client::tui::watch_chat_runtime_events;
}

#[test]
fn tui_chat_workflow_keeps_legacy_diagnostics_window() {
    let source = include_str!("../src/tui.rs");

    assert!(
        source.contains("get_session_diagnostics(endpoint, session_id, 0, 64)"),
        "TUI chat workflow should keep the legacy diagnostics event window of 64"
    );
}
