use anyhow::Result;

#[test]
fn mcp_registry_apply_renders_redacted_draft_state() {
    let rendered = zen_agent_tui::ui::render_mcp_registry_apply_for_test(
        &zen_agent_tui::client::McpRegistryApplySnapshot {
            state: "applied_pending_check".to_owned(),
            reason_code: "mcp.registry.applied_pending_check".to_owned(),
            config_revision: Some("sha256:reviewed-draft".to_owned()),
            next_action: "mcp check".to_owned(),
            redaction_marker: "REDACTED".to_owned(),
        },
    );
    assert!(rendered.contains("sha256:reviewed-draft"));
    assert!(rendered.contains("next_action=mcp check"));
    for forbidden in [
        "canonical_payload",
        "registry-bearer-secret",
        "approval-token-secret",
        "raw-sensitive-input",
    ] {
        assert!(!rendered.contains(forbidden));
    }
}
use std::path::PathBuf;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{sleep, Duration};
use uuid::Uuid;

#[test]
fn task_graph_diagnostics_render_service_owned_counts() {
    let snapshot = zen_agent_tui::client::TaskGraphDiagnosticsSnapshot {
        root_task_id: "parent-1".to_owned(),
        inspected_task_id: "parent-1".to_owned(),
        parent_task_id: None,
        graph_depth: 0,
        child_count: 2,
        running_child_count: 1,
        completed_child_count: 0,
        failed_child_count: 1,
        canceled_child_count: 0,
        waiting_approval_child_count: 0,
        progress_state: "child_failed".to_owned(),
        parent_propagation_state: "parent_resumable".to_owned(),
        resume_readiness: "ready".to_owned(),
        latest_child_failure: Some("child-2".to_owned()),
        latest_child_approval: None,
        children: vec![zen_agent_tui::client::TaskGraphChildDiagnosticsSnapshot {
            task_id: "child-2".to_owned(),
            lifecycle_state: "FAILED".to_owned(),
            relationship_kind: "delegated_subtask".to_owned(),
            propagation_policy: "continue_parent_with_child_failure_evidence".to_owned(),
            operator_reason: "operator evidence".to_owned(),
            progress_state: "child_failed".to_owned(),
        }],
        redaction_marker: "names_only".to_owned(),
    };

    let lines = zen_agent_tui::ui::format_task_graph_summary_lines(&snapshot);
    let rendered = zen_agent_tui::ui::render_task_graph_diagnostics_for_test(&snapshot, 100, 10);

    assert!(lines.contains("children=2"));
    assert!(lines.contains("running=1"));
    assert!(lines.contains("failed=1"));
    assert!(lines.contains("propagation=parent_resumable"));
    assert!(lines.contains("redaction=names_only"));
    assert!(rendered.contains("Task Graph"));
    assert!(rendered.contains("child_failed"));
}

#[test]
fn tui_renders_schedule_preview_queue() {
    let previews = vec![
        schedule_preview_fixture("sched-1", "trigger-1", "2026-05-18T09:00:00Z"),
        schedule_preview_fixture("sched-2", "", "2026-05-18T10:00:00Z"),
    ];

    let rendered = zen_agent_tui::ui::render_schedule_preview_queue_to_string(&previews, 180, 18);

    assert!(rendered.contains("sched-1"));
    assert!(rendered.contains("2026-05-18T09:00:00Z"));
    assert!(rendered.contains("gate=NORMAL"));
    assert!(rendered.contains("gate_reason=none"));
    assert!(rendered.contains("missed_run_policy: RUN_LATEST_ONLY"));
    assert!(rendered.contains("retry_policy: DEGRADE_AFTER_LIMIT"));
    assert!(rendered.contains("retry_posture=no retry scheduled in preview"));
    assert!(rendered.contains("blocked=none"));
    assert!(rendered.contains("degraded=none"));
    assert!(rendered.contains("side_effects: none"));
    assert!(rendered.contains("redaction_marker: names_only"));
}

#[test]
fn tui_renders_scheduled_automation_run_diagnostics() {
    let runs = vec![zen_agent_tui::client::ScheduledAutomationRunSnapshot {
        scheduled_automation_run_id: "run-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        watch_trigger_id: "trigger-1".to_owned(),
        kind: "OBSERVE_ONLY".to_owned(),
        state: "OBSERVED".to_owned(),
        dedupe_key: "WATCH_TRIGGER:trigger-1:RUN:1".to_owned(),
        scheduler_gate_policy: "NORMAL".to_owned(),
        scheduler_gate_reason: String::new(),
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        graph_evidence_pointer: "SCHEDULED_GRAPH_HANDOFF:WATCH_TRIGGER:trigger-1:RUN:1".to_owned(),
        ..Default::default()
    }];
    let tick = zen_agent_tui::client::ScheduledAutomationTickResult {
        deduped_count: 1,
        missed_count: 2,
        retry_scheduled_count: 3,
        ..Default::default()
    };

    let rendered = zen_agent_tui::ui::render_scheduled_automation_run_diagnostics_for_test(
        &runs,
        Some(&tick),
        180,
        12,
    );

    assert!(rendered.contains("run-1"));
    assert!(rendered.contains("state=OBSERVED"));
    assert!(rendered.contains("kind=OBSERVE_ONLY"));
    assert!(rendered.contains("dedupe_key=WATCH_TRIGGER:trigger-1:RUN:1"));
    assert!(rendered.contains("gate=NORMAL"));
    assert!(rendered.contains("gate_reason=none"));
    assert!(rendered.contains("blocked=none"));
    assert!(rendered.contains("degraded=none"));
    assert!(rendered.contains("graph_evidence_pointer=SCHEDULED_GRAPH_HANDOFF:"));
    assert!(rendered.contains("deduped_count=1"));
    assert!(rendered.contains("missed_count=2"));
    assert!(rendered.contains("retry_scheduled_count=3"));
}

fn schedule_preview_fixture(
    schedule_intent_id: &str,
    watch_trigger_id: &str,
    next_due_at: &str,
) -> zen_agent_tui::client::ScheduleRunPreviewSnapshot {
    zen_agent_tui::client::ScheduleRunPreviewSnapshot {
        schedule_intent_id: schedule_intent_id.to_owned(),
        watch_trigger_id: watch_trigger_id.to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        action_summary: "daily report".to_owned(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        timezone: "UTC".to_owned(),
        next_due_at: next_due_at.to_owned(),
        upcoming_due_at: vec![
            next_due_at.to_owned(),
            "2026-05-19T09:00:00Z".to_owned(),
            "2026-05-20T09:00:00Z".to_owned(),
        ],
        scheduler_gate_policy: "NORMAL".to_owned(),
        scheduler_gate_reason: String::new(),
        missed_run_policy: "RUN_LATEST_ONLY".to_owned(),
        missed_run_outcome: "no missed run".to_owned(),
        retry_policy: "DEGRADE_AFTER_LIMIT".to_owned(),
        retry_posture: "no retry scheduled in preview".to_owned(),
        reason_code: "schedule.preview.ready".to_owned(),
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        side_effects: "none".to_owned(),
        redaction_marker: "names_only".to_owned(),
    }
}

#[test]
fn status_screen_renders_control_plane_snapshot() {
    let snapshot = zen_agent_tui::client::ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "SERVING".to_owned(),
        crate_version: "0.1.0".to_owned(),
        protocol_version: "zenagent.control.v1".to_owned(),
        phase: "p5-m5".to_owned(),
        session_store_ready: true,
        supported_rpcs: vec![
            "GetSessionShell".to_owned(),
            "ListExtensions".to_owned(),
            "SubmitGatewayPrompt".to_owned(),
            "ListCompatibility".to_owned(),
            "GetProviderStatus".to_owned(),
            "ListModels".to_owned(),
            "SwitchModel".to_owned(),
            "StartSession".to_owned(),
            "GetSession".to_owned(),
            "SubmitPrompt".to_owned(),
            "GetSessionTranscript".to_owned(),
            "WatchSessionEvents".to_owned(),
            "InterruptSession".to_owned(),
            "ResumeSession".to_owned(),
            "ListTasks".to_owned(),
            "GetTask".to_owned(),
            "CancelTask".to_owned(),
            "WatchTaskEvents".to_owned(),
            "GetSessionDiagnostics".to_owned(),
            "GetTaskDiagnostics".to_owned(),
        ],
        skill_packages: vec![
            zen_agent_tui::client::SkillPackageSummarySnapshot {
                name: "skill.safe-execution".to_owned(),
                description: String::new(),
                version: String::new(),
                category: String::new(),
                tags: vec![],
                source: "Static".to_owned(),
                format: String::new(),
                runtime_state: "enabled".to_owned(),
                disabled_reason: String::new(),
                scan_verdict: "allow".to_owned(),
                is_attachable: true,
                readiness_state: "ready".to_owned(),
                linked_file_count: 0,
                latest_evidence_kind: "attached".to_owned(),
                latest_evidence_reason_code: String::new(),
                latest_evidence_reason: String::new(),
                reason_code: "skill.package.ready".to_owned(),
                attach_decision: "attachable".to_owned(),
                script_warning_count: 0,
                unsafe_linked_file_count: 0,
                oversized_linked_file_count: 0,
                redaction_marker: "names_only".to_owned(),
                authoring_status: "clean".to_owned(),
                authoring_issue_count: 0,
                authoring_error_count: 0,
                authoring_warning_count: 0,
            },
            zen_agent_tui::client::SkillPackageSummarySnapshot {
                name: "skill.disabled".to_owned(),
                description: String::new(),
                version: String::new(),
                category: String::new(),
                tags: vec![],
                source: "Profile".to_owned(),
                format: String::new(),
                runtime_state: "disabled".to_owned(),
                disabled_reason: "operator disabled".to_owned(),
                scan_verdict: "allow".to_owned(),
                is_attachable: false,
                readiness_state: "disabled".to_owned(),
                linked_file_count: 0,
                latest_evidence_kind: "skipped".to_owned(),
                latest_evidence_reason_code: "operator_disabled".to_owned(),
                latest_evidence_reason: "operator disabled".to_owned(),
                reason_code: "skill.package.disabled".to_owned(),
                attach_decision: "skipped".to_owned(),
                script_warning_count: 0,
                unsafe_linked_file_count: 0,
                oversized_linked_file_count: 0,
                redaction_marker: "names_only".to_owned(),
                authoring_status: "clean".to_owned(),
                authoring_issue_count: 0,
                authoring_error_count: 0,
                authoring_warning_count: 0,
            },
            zen_agent_tui::client::SkillPackageSummarySnapshot {
                name: "skill.setup-needed".to_owned(),
                description: String::new(),
                version: String::new(),
                category: String::new(),
                tags: vec![],
                source: "Workspace".to_owned(),
                format: String::new(),
                runtime_state: "enabled".to_owned(),
                disabled_reason: String::new(),
                scan_verdict: "warn".to_owned(),
                is_attachable: false,
                readiness_state: "setup_needed".to_owned(),
                linked_file_count: 0,
                latest_evidence_kind: "skipped".to_owned(),
                latest_evidence_reason_code: "missing_env".to_owned(),
                latest_evidence_reason: "requires API_TOKEN".to_owned(),
                reason_code: "skill.package.setup_needed".to_owned(),
                attach_decision: "skipped".to_owned(),
                script_warning_count: 1,
                unsafe_linked_file_count: 0,
                oversized_linked_file_count: 0,
                redaction_marker: "names_only".to_owned(),
                authoring_status: "warnings".to_owned(),
                authoring_issue_count: 1,
                authoring_error_count: 0,
                authoring_warning_count: 1,
            },
        ],
        remote_registries: vec![],
        remote_staged_proposals: vec![],
    };

    let rendered = zen_agent_tui::ui::render_status_to_string(&snapshot, 140, 28);

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));
    assert!(rendered.contains("GetSessionShell"));
    assert!(rendered.contains("StartSession"));
    assert!(rendered.contains("GetSession"));
    assert!(rendered.contains("SubmitPrompt"));
    assert!(rendered.contains("GetSessionTranscript"));
    assert!(rendered.contains("WatchSessionEvents"));
    assert!(rendered.contains("InterruptSession"));
    assert!(rendered.contains("ResumeSession"));
    assert!(rendered.contains("p5-m5"));
    assert!(rendered.contains("ListExtensions"));
    assert!(rendered.contains("SubmitGatewayPrompt"));
    assert!(rendered.contains("ListCompatibility"));
    assert!(rendered.contains("GetProviderStatus"));
    assert!(rendered.contains("ListModels"));
    assert!(rendered.contains("SwitchModel"));
    assert!(rendered.contains("ListTasks"));
    assert!(rendered.contains("GetTask"));
    assert!(rendered.contains("CancelTask"));
    assert!(rendered.contains("WatchTaskEvents"));
    assert!(rendered.contains("GetSessionDiagnostics"));
    assert!(rendered.contains("GetTaskDiagnostics"));
    assert!(rendered.contains("Unified Skills"));
    assert!(rendered.contains("skill catalog has not been loaded"));
    assert!(!rendered.contains("Skill Packages"));
    assert!(!rendered.contains("reason=skill.package.ready"));
    assert!(!rendered.contains("operator disabled"));
}

#[test]
fn tui_status_renders_remote_registry_review_summary() {
    let snapshot = zen_agent_tui::client::ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "SERVING".to_owned(),
        crate_version: "0.1.0".to_owned(),
        protocol_version: "zenagent.control.v1".to_owned(),
        phase: "p5-m5".to_owned(),
        session_store_ready: true,
        supported_rpcs: vec!["ListRemoteRegistries".to_owned()],
        skill_packages: vec![],
        remote_registries: vec![
            zen_agent_tui::client::RemoteRegistrySourceOperatorSnapshot {
                registry_id: "registry.docs".to_owned(),
                display_name: "Docs Registry".to_owned(),
                enabled: true,
                transport: "file".to_owned(),
                latest_refresh_reason_code: Some("remote_registry.refresh.succeeded".to_owned()),
                latest_refresh_entry_count: 1,
                latest_refresh_blocked_entry_count: 0,
                redaction_marker: "names_only".to_owned(),
                next_action: Some("Review catalog entries.".to_owned()),
                ..Default::default()
            },
        ],
        remote_staged_proposals: vec![
            zen_agent_tui::client::RemoteRegistryStagedProposalSnapshot {
                proposal_id: "proposal.registry.docs.1".to_owned(),
                registry_id: "registry.docs".to_owned(),
                entry_id: "skill.docs-search".to_owned(),
                target_kind: "skill_package.import_candidate".to_owned(),
                state: "staged".to_owned(),
                redaction_marker: "names_only".to_owned(),
                ..Default::default()
            },
        ],
    };

    let rendered = zen_agent_tui::ui::render_status_to_string(&snapshot, 140, 30);
    assert!(rendered.contains("registry.docs"));
    assert!(rendered.contains("remote_registry.refresh.succeeded"));
    assert!(rendered.contains("proposal.registry.docs.1"));
    assert!(!rendered.contains("sk-live-secret"));
}

#[test]
fn chat_screen_renders_transcript_task_and_approval_state() {
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "AssistantTurnCompleted"),
        transcript: transcript_snapshot(
            "session-1",
            vec![("user", "hello"), ("assistant", "stub-echo: hello")],
        ),
        latest_task: Some(task_snapshot("task-1", "WAITING_APPROVAL")),
        latest_approval: Some(approval_snapshot("approval-1", "PENDING")),
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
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

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 120, 30);

    assert!(rendered.contains("Chat"));
    assert!(rendered.contains("session-1"));
    assert!(rendered.contains("stub-echo: hello"));
    assert!(rendered.contains("task-1"));
    assert!(rendered.contains("WAITING_APPROVAL"));
    assert!(rendered.contains("approval-1"));
    assert!(rendered.contains("PENDING"));
    assert!(rendered.contains("Composer"));
}

#[test]
fn chat_screen_renders_denied_approval_note() {
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "AssistantTurnCompleted"),
        transcript: transcript_snapshot(
            "session-1",
            vec![
                ("user", "approval:deploy prod"),
                ("assistant", "stub-approval-denied: deploy prod"),
            ],
        ),
        latest_task: Some(task_snapshot("task-1", "CANCELED")),
        latest_approval: Some(denied_approval_snapshot("approval-1", "not safe")),
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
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

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 120, 30);

    assert!(rendered.contains("approval-1"));
    assert!(rendered.contains("DENIED"));
    assert!(rendered.contains("not safe"));
    assert!(rendered.contains("CANCELED"));
}

#[test]
fn tui_approval_safety_smoke() {
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "ApprovalRequired"),
        transcript: transcript_snapshot("session-1", vec![("user", "run shell")]),
        latest_task: Some(task_snapshot("task-1", "WAITING_APPROVAL")),
        latest_approval: Some(zen_agent_tui::client::ApprovalRequestSnapshot {
            approval_request_id: "approval-1".to_owned(),
            task_id: "task-1".to_owned(),
            approval_state: "PENDING".to_owned(),
            requested_action: "native.shell.run".to_owned(),
            reason: "workspace shell command".to_owned(),
            resolution_note: String::new(),
            command: Some("cargo test -q".to_owned()),
            path: None,
            workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
            authorization_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
            working_directory: Some("E:/taiyi-soft/zen-agent".to_owned()),
            sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
            estimated_tool_units: 3,
            risk_reason: "shell command can read workspace state".to_owned(),
            pattern_key:
                "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q"
                    .to_owned(),
            operator_explanation: "Runs a shell command inside the configured workspace."
                .to_owned(),
            remembered_decision_state: "NONE".to_owned(),
        }),
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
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

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 160, 30);

    assert!(rendered.contains("WORKSPACE_SHELL"));
    assert!(rendered.contains("cargo test -q"));
    assert!(rendered.contains("risk="));
    assert!(rendered.contains("remembered=NONE"));
}

#[test]
fn chat_screen_renders_background_job_identity_and_state() {
    let mut task = task_snapshot("task-1", "COMPLETED");
    task.latest_background_job_state = "SUCCEEDED".to_owned();
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "BackgroundJobCompleted"),
        transcript: transcript_snapshot(
            "session-1",
            vec![
                ("user", "background:echo operational"),
                ("assistant", "stub-background: echoed operational"),
            ],
        ),
        latest_task: Some(task),
        latest_approval: None,
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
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

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 120, 30);

    assert!(rendered.contains("background"));
    assert!(rendered.contains("SUCCEEDED"));
    assert!(rendered.contains("BackgroundJobCompleted"));
}

#[test]
fn tui_chat_state_reduces_streaming_events_into_renderable_state() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());

    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 2,
        event_type: "ModelCallStarted".to_owned(),
        payload_json: r#"{"task_id":"task-1","provider":"stub","model":"stub"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 4,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 3,
        event_type: "AssistantDelta".to_owned(),
        payload_json:
            r#"{"task_id":"task-1","delta_text":"hello","delta_index":0,"is_final_delta":false}"#
                .to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 4,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 4,
        event_type: "TaskStateChanged".to_owned(),
        payload_json:
            r#"{"task_id":"task-1","from_state":"RUNNING","to_state":"COMPLETED","reason":"done"}"#
                .to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 4,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });

    assert_eq!(state.assistant_stream_text, "hello");
    assert_eq!(state.latest_task_state.as_deref(), Some("COMPLETED"));
    assert_eq!(state.latest_sequence_no, 4);
}

#[test]
fn tui_chat_state_keeps_pending_approval_and_stream_text_across_interrupt_resume_events() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());

    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 2,
        event_type: "AssistantDelta".to_owned(),
        payload_json:
            r#"{"task_id":"task-1","delta_text":"partial","delta_index":0,"is_final_delta":false}"#
                .to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 5,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 3,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: r#"{"approval_request_id":"approval-1","task_id":"task-1","requested_action":"native.fs.write","reason":"requires approval","command":null,"path":"m2.txt","workspace_root":"E:/work","sandbox_profile_name":"WORKSPACE_WRITE","estimated_tool_units":1,"risk_reason":"writes file","pattern_key":"native.fs.write:m2.txt","operator_explanation":"file write requires approval"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 5,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 4,
        event_type: "SessionInterrupted".to_owned(),
        payload_json: r#"{"reason":"operator request"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 5,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 5,
        event_type: "SessionResumed".to_owned(),
        payload_json: r#"{"resumed_from":"INTERRUPTED"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 5,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });

    assert_eq!(state.assistant_stream_text, "partial");
    assert_eq!(
        state.latest_approval_request_id.as_deref(),
        Some("approval-1")
    );
    assert_eq!(state.latest_approval_state.as_deref(), Some("PENDING"));
    assert_eq!(state.latest_task_id.as_deref(), Some("task-1"));
    assert_eq!(state.latest_task_state.as_deref(), Some("WAITING_APPROVAL"));
    assert_eq!(state.latest_sequence_no, 5);
    assert!(state.transcript_lines.iter().any(|line| {
        line.contains("assistant(pending approval): waiting for approval to write m2.txt")
    }));
    assert!(state.status_line.contains("session resumed"));
}

#[test]
fn tui_chat_state_clears_pending_approval_feedback_after_resolution() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());

    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 2,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: r#"{"approval_request_id":"approval-1","task_id":"task-1","requested_action":"native.fs.write","reason":"requires approval","command":null,"path":"guess_number.py","workspace_root":"E:/work","sandbox_profile_name":"WORKSPACE_WRITE","estimated_tool_units":1,"risk_reason":"writes file","pattern_key":"native.fs.write:guess_number.py","operator_explanation":"file write requires approval"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 4,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 3,
        event_type: "ApprovalResolved".to_owned(),
        payload_json: r#"{"approval_request_id":"approval-1","task_id":"task-1","decision":"APPROVED","note":"approved from tui"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 4,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });

    assert!(!state
        .transcript_lines
        .iter()
        .any(|line| line.starts_with("assistant(pending approval): ")));
    assert_eq!(state.latest_approval_state.as_deref(), Some("APPROVED"));
}

#[test]
fn tui_chat_snapshot_does_not_restore_pending_approval_feedback_after_resolution() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.transcript_lines = vec![
        "user: write a game".to_owned(),
        "assistant(pending approval): waiting for approval to write guess_number_game.py"
            .to_owned(),
    ];
    state.latest_approval_state = Some("APPROVED".to_owned());

    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "AssistantTurnCompleted"),
        transcript: transcript_snapshot(
            "session-1",
            vec![
                ("user", "write a game"),
                ("assistant", "file has been written"),
            ],
        ),
        latest_task: Some(task_snapshot("task-1", "COMPLETED")),
        latest_approval: None,
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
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

    state.apply_chat_snapshot(&snapshot);

    assert!(state
        .transcript_lines
        .iter()
        .any(|line| line == "assistant: file has been written"));
    assert!(!state
        .transcript_lines
        .iter()
        .any(|line| line.starts_with("assistant(pending approval): ")));
}

#[test]
fn tui_chat_snapshot_does_not_drop_locally_observed_assistant_output() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.transcript_lines = vec![
        "user: 查看工作区的内容".to_owned(),
        "assistant: 当前工作区包含 bins、crates 和 docs".to_owned(),
    ];
    state.assistant_stream_text = "正在补充细节".to_owned();

    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "RUNNING", "UserPromptSubmitted"),
        transcript: transcript_snapshot("session-1", vec![("user", "查看工作区的内容")]),
        latest_task: Some(task_snapshot("task-1", "RUNNING")),
        latest_approval: None,
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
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

    state.apply_chat_snapshot(&snapshot);

    assert!(state
        .transcript_lines
        .iter()
        .any(|line| line.contains("assistant: 当前工作区包含 bins、crates 和 docs")));
    assert_eq!(state.assistant_stream_text, "正在补充细节");
}

#[test]
fn tui_chat_snapshot_replaces_transcript_when_switching_sessions() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.transcript_lines = vec![
        "user: marker-from-session-1".to_owned(),
        "assistant: stay only on session-1".to_owned(),
    ];
    state.assistant_stream_text = "stale stream from session-1".to_owned();

    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-2", "IDLE", "AssistantTurnCompleted"),
        transcript: transcript_snapshot(
            "session-2",
            vec![
                ("user", "marker-from-session-2"),
                ("assistant", "fresh reply for session-2"),
            ],
        ),
        latest_task: Some(task_snapshot("task-2", "COMPLETED")),
        latest_approval: None,
        budget_usage: budget_snapshot("session-2"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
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

    state.apply_chat_snapshot(&snapshot);

    assert_eq!(state.session_id, "session-2");
    assert_eq!(
        state.transcript_lines,
        vec![
            "user: marker-from-session-2".to_owned(),
            "assistant: fresh reply for session-2".to_owned(),
        ]
    );
    assert!(state.assistant_stream_text.is_empty());
    assert!(!state
        .transcript_lines
        .iter()
        .any(|line| line.contains("marker-from-session-1")));
}

#[test]
fn tui_session_diagnostics_renders_latest_tool_outcome_contract() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        latest_tool_name: "native.fs.write".to_owned(),
        latest_tool_outcome: "FAILED".to_owned(),
        latest_tool_contract_kind: "tool_failed".to_owned(),
        latest_tool_not_executed: false,
        latest_tool_message: "tool execution failed".to_owned(),
        latest_failure_chain: Some(
            "latest_failure_chain: latest tool: native.fs.write outcome=FAILED contract=tool_failed"
                .to_owned(),
        ),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 260, 30);

    assert!(rendered.contains("native.fs.write"));
    assert!(rendered.contains("FAILED"));
    assert!(rendered.contains("tool_failed"));
    assert!(rendered.contains("latest_failure_chain"));
}

#[test]
fn memory_deposition_and_recall_diagnostics_render_without_memory_previews() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        memory_deposition: Some(zen_agent_tui::client::MemoryDepositionDiagnosticsSnapshot {
            policy_enabled: true,
            archivist_mode: "operatorized".to_owned(),
            archivist_trigger: "turn_completed".to_owned(),
            archivist_preset: "explicit_only".to_owned(),
            threshold_opt_in_effective: false,
            threshold_turn_count: 0,
            threshold_tool_call_count: 0,
            threshold_context_pressure_basis_points: 0,
            latest_threshold_outcome: None,
            latest_run_trigger: Some("turn_completed".to_owned()),
            latest_run_source_sequence_start: Some(17),
            latest_run_source_sequence_end: Some(23),
            proposed_count: 4,
            skipped_count: 1,
            accepted_count: 2,
            degraded_count: 0,
            duplicate_count: 1,
            latest_candidate_kind: Some("fact".to_owned()),
            latest_candidate_state: Some("skipped".to_owned()),
            latest_skip_reason: Some("duplicate".to_owned()),
            latest_degraded_reason: None,
            latest_confidence_label: Some("high".to_owned()),
            accepted_write_count: 2,
            accepted_write_sanitization_posture: "sanitized".to_owned(),
            confidence_vs_recall_score_note: "deposition confidence is distinct from recall score"
                .to_owned(),
            diagnostics_degraded_reason: None,
            hygiene: None,
        }),
        memory_recall_tool: Some(zen_agent_tui::client::MemoryRecallToolDiagnosticsSnapshot {
            state: "matched".to_owned(),
            reason: "results_found".to_owned(),
            citation_count: 2,
            summary: Some("2 bounded citations".to_owned()),
            rendered_chars: 180,
            diagnostics_degraded_reason: None,
            adapter_path: String::new(),
            candidate_count: 0,
            scored_count: 0,
            post_min_score_count: 0,
            selected_count: 0,
            zero_match_bucket: None,
            degraded_reason: None,
            top_result_breakdown: None,
        }),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 260, 80);

    assert!(rendered.contains("archivist=operatorized"));
    assert!(rendered.contains("source=17..23"));
    assert!(rendered.contains("proposed=4 skipped=1 accepted=2 degraded=0 duplicate=1"));
    assert!(rendered.contains("candidate=fact/skipped reason=duplicate confidence=high"));
    assert!(rendered.contains("accepted_writes=2 sanitization=sanitized"));
    assert!(rendered.contains("confidence is distinct from recall score"));
    assert!(rendered.contains("recall_tool=matched/results_found citations=2 chars=180"));
    assert!(!rendered.contains("memory preview"));
}

#[test]
fn tui_renders_service_owned_bounded_recall_linkage_without_content() {
    let mut snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.memory_recall_state = Some("OK".to_owned());
    snapshot.memory_recall_count = Some(2);
    snapshot.memory_recall_adapter_path = Some("fts".to_owned());
    snapshot.memory_recall_candidate_count = Some(9);
    snapshot.memory_recall_scored_count = Some(5);
    snapshot.memory_recall_post_min_score_count = Some(3);
    snapshot.memory_recall_selected_count = Some(2);
    snapshot.memory_recall_zero_match_bucket = None;
    snapshot.memory_recall_degraded_reason = None;
    snapshot.memory_recall_top_result_breakdown =
        Some("v1 adapter=fts title_exact=0 title_partial=0 content_term=0 scope_boost=6 importance_boost=8 recency_boost=0 fts_rank_component=321".to_owned());
    snapshot.tool_rule_projection_state = Some("ok".to_owned());
    snapshot.tool_rule_projection_count = Some(1);
    snapshot.tool_rule_projection_rendered_chars = Some(128);
    snapshot.tool_rule_projection_truncated = Some(false);
    snapshot.tool_rule_projection_note = Some("used_tool_rules".to_owned());

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 140, 36);

    assert!(rendered.contains("recall_quality: adapter=fts"));
    assert!(rendered.contains("candidates=9"));
    assert!(rendered.contains("scored=5"));
    assert!(rendered.contains("post_min_score=3"));
    assert!(rendered.contains("selected=2"));
    assert!(rendered.contains("importance_boost=8"));
    assert!(rendered.contains("tool_rule_projection: state=ok count=1 rendered_chars=128 truncated=false note=used_tool_rules"));
    assert!(!rendered.contains("tool-rule-grpc-secret"));
    assert!(!rendered.contains("raw memory"));
}

#[tokio::test]
async fn tui_fetches_service_owned_bounded_recall_diagnostics() -> Result<()> {
    let database_url = temp_sqlite_database_url("tui-smoke-bounded-recall");
    let workspace_root = std::env::current_dir()?;
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_with_database(&database_url).await?;
    wait_for_serving(&endpoint).await?;
    let session_id = zen_agent_service::integration_test::seed_bounded_recall_session(
        &database_url,
        &workspace_root,
    )
    .await?;
    let rendered =
        zen_agent_tui::run_session_diagnostics_once_for_test(endpoint, session_id, 140, 80).await?;

    assert!(rendered.contains("memory:"));
    assert!(rendered.contains("recall"));
    assert!(rendered.contains("recall_quality:"));
    assert!(rendered.contains("importance_boost=8"));
    assert!(rendered.contains("tool_rule_projection: state=ok"));
    assert!(!rendered.contains("tool-rule-grpc-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn tui_session_diagnostics_renders_compression_retry_surface() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        latest_checkpoint_layer: Some("microcompact".to_owned()),
        latest_checkpoint_gap: Some(3),
        latest_retry_state: Some("succeeded".to_owned()),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 260, 30);

    assert!(rendered.contains("compression:"));
    assert!(rendered.contains("checkpoint=microcompact"));
    assert!(rendered.contains("gap=3"));
    assert!(rendered.contains("retry=succeeded"));
}

#[test]
fn tui_session_diagnostics_renders_llm_compaction_operator_surface() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        latest_checkpoint_id: Some("checkpoint-1".to_owned()),
        latest_checkpoint_layer: Some("microcompact".to_owned()),
        latest_checkpoint_source_sequence_start: Some(10),
        latest_checkpoint_source_sequence_end: Some(42),
        llm_compaction_active_mode: Some("llm_assisted".to_owned()),
        llm_compaction_breaker_state: Some("closed".to_owned()),
        latest_llm_compaction_attempt_layer: Some("microcompact".to_owned()),
        latest_llm_compaction_attempt_state: Some("succeeded".to_owned()),
        latest_llm_compaction_fallback_reason: Some("deterministic".to_owned()),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 260, 30);

    assert!(rendered.contains("compression:"));
    assert!(rendered.contains("source=10..42"));
    assert!(rendered.contains("llm_mode=llm_assisted"));
    assert!(rendered.contains("breaker=closed"));
    assert!(rendered.contains("llm_attempt=succeeded:microcompact"));
    assert!(rendered.contains("fallback=deterministic"));
}

#[test]
fn tui_session_diagnostics_renders_v0_10_3_effective_units() {
    let raw_tool_sentinel = "v0.10.3 m4 raw tool payload should not render";
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        context_effective_units_before: Some(7200),
        context_effective_units_after: Some(4100),
        reduction_apply_mode: Some("ProjectionReload".to_owned()),
        reduction_apply_degraded_reason: Some("none".to_owned()),
        latest_tool_message: raw_tool_sentinel.to_owned(),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 260, 30);

    assert!(rendered.contains("context_effective_units before=7200 after=4100"));
    assert!(rendered.contains("apply=ProjectionReload"));
    assert!(rendered.contains("degraded=none"));
    assert!(!rendered.contains(raw_tool_sentinel));
}

#[test]
fn tui_session_diagnostics_renders_streaming_provider_evidence() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        latest_thinking_delta_count: Some(2),
        latest_thinking_event_summary: Some("thinking_deltas=2 latest_delta_index=1".to_owned()),
        latest_provider_usage_summary: Some(
            "cost-test/stream-model input=11 output=7 total=18".to_owned(),
        ),
        latest_provider_cost_summary: Some(
            "cost-test/stream-model state=cost_unknown currency=unknown total_microunits=unknown reason=provider_cost_catalog_unavailable"
                .to_owned(),
        ),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 260, 30);

    assert!(rendered.contains("streaming_evidence:"));
    assert!(rendered.contains("thinking_count=2"));
    assert!(rendered.contains("thinking_deltas=2 latest_delta_index=1"));
    assert!(rendered.contains("input=11 output=7 total=18"));
    assert!(rendered.contains("state=cost_unknown"));
}

#[test]
fn tui_session_diagnostics_renders_hook_runtime_event_surface() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        session: session_snapshot("session-hook-1", "IDLE", "HookLifecycleObserved"),
        runtime_events: vec![zen_agent_tui::client::RuntimeEventSnapshot {
            session_id: "session-hook-1".to_owned(),
            sequence_no: 7,
            event_type: "HookLifecycleObserved".to_owned(),
            payload_json: r#"{"check_id":"hook.lifecycle","reason_code":"readiness.hook.ready"}"#
                .to_owned(),
            recorded_at: "2026-05-22T00:00:00Z".to_owned(),
            requested_after_sequence_no: 0,
            latest_sequence_no: 7,
            replay_kind: "live".to_owned(),
            stream_terminal: false,
        }],
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 160, 30);

    assert!(rendered.contains("HookLifecycleObserved"));
    assert!(rendered.contains("Runtime Events"));
    assert!(rendered.contains("session-hook-1"));
}

#[test]
fn tui_session_diagnostics_renders_m4_tool_catalog() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        tool_diagnostics: Some(zen_agent_tui::client::ToolDiagnosticsSnapshot {
            registered_tool_count: 8,
            visible_tool_count: 8,
            conflict_count: 0,
            toolsets: vec![
                "core".to_owned(),
                "filesystem".to_owned(),
                "legacy".to_owned(),
                "shell".to_owned(),
            ],
            tools: vec![zen_agent_tui::client::ToolDiagnosticsEntrySnapshot {
                name: "native.fs.read".to_owned(),
                description: "Read file".to_owned(),
                source: "static_builtin".to_owned(),
                category: "filesystem".to_owned(),
                scope: "model_visible".to_owned(),
                permission_level: "read".to_owned(),
                toolset: "filesystem".to_owned(),
                required_sandbox_capabilities: vec!["workspace_read".to_owned()],
                requires_approval_hint: false,
                availability: "available".to_owned(),
                is_high_frequency: true,
                max_result_bytes: Some(16_384),
                default_compaction_rule: "builtin_default".to_owned(),
                concurrency_safe: true,
                model_visible: true,
                visibility_reason_code: "VISIBLE".to_owned(),
                visibility_reason: "tool is model-visible".to_owned(),
            }],
            conflicts: vec![],
            executable_sources: vec![zen_agent_tui::client::ExecutableSourceDiagnosticsSnapshot {
                source_kind: "plugin.local".to_owned(),
                source_id: "plugin.local.echo".to_owned(),
                source_version: "0.1.0".to_owned(),
                display_name: "Echo Plugin".to_owned(),
                enabled: true,
                state: "catalog_visible".to_owned(),
                reason_code: "executable_source.catalog.visible".to_owned(),
                trust_policy_ref: Some("trust.plugin.local.echo".to_owned()),
                required_sandbox_capabilities: vec!["local_process".to_owned()],
                requires_approval_count: 1,
                tool_count: 1,
                normalized_tool_names: vec!["plugin.echo.run".to_owned()],
                required_env_names: vec!["ECHO_TOKEN".to_owned()],
                required_config_keys: vec!["echo.endpoint".to_owned()],
                conflict_tool_names: vec![],
                conflict_source_names: vec![],
                next_action: None,
                lifecycle_state: "catalog_visible".to_owned(),
                latest_lifecycle_reason_code: String::new(),
                latest_lifecycle_reason: String::new(),
                recoverable: false,
                rollback_posture: "none".to_owned(),
                latest_runtime_kind: "node".to_owned(),
                latest_runtime_source: "managed_cache".to_owned(),
                latest_runtime_state: "ready".to_owned(),
                latest_runtime_version: "20.11.1".to_owned(),
                latest_runtime_path_label: "runtime://plugin.local.echo/node".to_owned(),
                latest_runtime_reason_code: "runtime.resolution.ready".to_owned(),
            }],
            mcp_runtime: Some(zen_agent_tui::client::McpRuntimeDiagnosticsSnapshot {
                configured_server_count: 1,
                active_connection_count: 1,
                degraded_connection_count: 0,
                conflict_count: 0,
                servers: vec![zen_agent_tui::client::McpServerDiagnosticsSnapshot {
                    server_id: "docs".to_owned(),
                    transport: "http".to_owned(),
                    endpoint_summary: "https://mcp.example.test".to_owned(),
                    network_egress_posture: "allowed".to_owned(),
                    tls_policy: "required".to_owned(),
                    connection_state: "catalog_visible".to_owned(),
                    catalog_state: "catalog_visible".to_owned(),
                    trust_state: "trusted".to_owned(),
                    read_only: true,
                    tool_count: 1,
                    resource_count: 0,
                    conflict_owners: vec![],
                    reason_code: "mcp.catalog.conflict".to_owned(),
                    degraded_reason: String::new(),
                    latest_check_reason_code: String::new(),
                    latest_check_message: String::new(),
                    latest_check_checked_at: String::new(),
                    latest_check_transport: "http".to_owned(),
                    latest_check_network_egress_posture: "allowed".to_owned(),
                    latest_check_tls_policy: "required".to_owned(),
                    latest_runtime_kind: String::new(),
                    latest_runtime_source: String::new(),
                    latest_runtime_state: String::new(),
                    latest_runtime_version: String::new(),
                    latest_runtime_path_label: String::new(),
                    latest_runtime_reason_code: String::new(),
                }],
                latest_resource_read: None,
                latest_tool_invoke: Some(zen_agent_tui::client::McpToolInvokeOutcomeSnapshot {
                    server_id: "docs".to_owned(),
                    transport: "http".to_owned(),
                    normalized_tool_name: "mcp.docs.search_docs".to_owned(),
                    raw_tool_name: "search_docs".to_owned(),
                    outcome: "SUCCEEDED".to_owned(),
                    original_bytes: 128,
                    returned_bytes: 128,
                    truncated: false,
                    reason_code: "mcp.tool.invoke_succeeded".to_owned(),
                    truncation_reason_code: "mcp.output.truncated".to_owned(),
                }),
            }),
        }),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_tool_diagnostics_for_test(&snapshot);
    let tool_rendered = zen_agent_tui::ui::render_tool_diagnostics_for_test(&snapshot);

    assert!(rendered.contains("registered=8"));
    assert!(rendered.contains("native.fs.read"));
    assert!(rendered.contains("visibility=VISIBLE"));
    assert!(rendered.contains("mcp: servers=1 active=1 degraded=0 conflicts=0"));
    assert!(rendered.contains("mcp.server docs transport=http"));
    assert!(rendered.contains("state=catalog_visible"));
    assert!(rendered.contains("transport=http"));
    assert!(rendered.contains("endpoint=https://mcp.example.test"));
    assert!(rendered.contains("network=allowed"));
    assert!(rendered.contains("tls=required"));
    assert!(rendered.contains("catalog=catalog_visible"));
    assert!(rendered.contains("trust=trusted"));
    assert!(rendered.contains("read_only=true"));
    assert!(rendered.contains("reason=mcp.catalog.conflict"));
    assert!(tool_rendered.contains("mcp.latest_tool_invoke mcp.docs.search_docs"));
    assert!(tool_rendered.contains("transport=http"));
    assert!(tool_rendered.contains("raw=search_docs"));
    assert!(tool_rendered.contains("original=128"));
    assert!(tool_rendered.contains("truncation=mcp.output.truncated"));
    assert!(tool_rendered.contains("Executable sources:"));
    assert!(tool_rendered.contains("plugin.local.echo"));
    assert!(tool_rendered.contains("plugin.echo.run"));
    assert!(tool_rendered.contains("catalog_visible"));
    assert!(tool_rendered.contains("trust.plugin.local.echo"));
    assert!(tool_rendered.contains("local_process"));
    assert!(tool_rendered.contains("ECHO_TOKEN"));
    assert!(tool_rendered
        .contains("runtime=kind:node source:managed_cache state:ready version:20.11.1"));
    assert!(tool_rendered.contains("path_label:runtime://plugin.local.echo/node"));
    assert!(!tool_rendered.contains("SECRET_VALUE"));
}

#[test]
fn tui_renders_mcp_operator_snapshot() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        tool_diagnostics: Some(zen_agent_tui::client::ToolDiagnosticsSnapshot {
            registered_tool_count: 1,
            visible_tool_count: 1,
            conflict_count: 0,
            toolsets: vec![],
            tools: vec![],
            conflicts: vec![],
            executable_sources: vec![],
            mcp_runtime: Some(zen_agent_tui::client::McpRuntimeDiagnosticsSnapshot {
                configured_server_count: 1,
                active_connection_count: 1,
                degraded_connection_count: 0,
                conflict_count: 0,
                servers: vec![zen_agent_tui::client::McpServerDiagnosticsSnapshot {
                    server_id: "docs".to_owned(),
                    transport: "http".to_owned(),
                    endpoint_summary: "https://mcp.example.test".to_owned(),
                    network_egress_posture: "allowed".to_owned(),
                    tls_policy: "required".to_owned(),
                    connection_state: "ready".to_owned(),
                    catalog_state: "catalog_visible".to_owned(),
                    trust_state: "trusted".to_owned(),
                    read_only: true,
                    tool_count: 1,
                    resource_count: 2,
                    conflict_owners: vec![],
                    reason_code: "mcp.operator.check.succeeded".to_owned(),
                    degraded_reason: String::new(),
                    latest_check_reason_code: "mcp.operator.check.succeeded".to_owned(),
                    latest_check_message: "startup=started".to_owned(),
                    latest_check_checked_at: "2026-05-25T00:00:00Z".to_owned(),
                    latest_check_transport: "http".to_owned(),
                    latest_check_network_egress_posture: "allowed".to_owned(),
                    latest_check_tls_policy: "required".to_owned(),
                    latest_runtime_kind: "node".to_owned(),
                    latest_runtime_source: "managed_cache".to_owned(),
                    latest_runtime_state: "ready".to_owned(),
                    latest_runtime_version: "v22.11.0".to_owned(),
                    latest_runtime_path_label: "managed-cache".to_owned(),
                    latest_runtime_reason_code: "runtime.ready".to_owned(),
                }],
                latest_resource_read: None,
                latest_tool_invoke: None,
            }),
        }),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_tool_diagnostics_for_test(&snapshot);

    assert!(rendered.contains("mcp.operator: servers=1 latest_checks=1"));
    assert!(rendered.contains("mcp.server docs transport=http"));
    assert!(rendered.contains("state=ready"));
    assert!(rendered.contains("transport=http"));
    assert!(rendered.contains("endpoint=https://mcp.example.test"));
    assert!(rendered.contains("network=allowed"));
    assert!(rendered.contains("tls=required"));
    assert!(rendered.contains("latest_check=mcp.operator.check.succeeded"));
    assert!(rendered.contains(
        "runtime=kind:node source:managed_cache state:ready version:v22.11.0 path_label:managed-cache"
    ));
    assert!(rendered.contains("check_message=startup=started"));
    assert!(!rendered.contains("DOCS_TOKEN_VALUE"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));
}

#[test]
fn tui_renders_mcp_authorization_status_without_persisting_user_code() {
    let status = zen_agent_tui::client::McpAuthorizationSnapshot {
        server_id: "docs".to_owned(),
        state: "device_pending".to_owned(),
        reason_code: "mcp.authorization.device_pending".to_owned(),
        job_id: "job-7".to_owned(),
        job_state: "pending".to_owned(),
        next_action: "mcp authorization-status docs".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "device_authorization".to_owned(),
        binding_digest: String::new(),
    };

    let rendered = zen_agent_tui::ui::render_mcp_authorization_for_test(&status);

    assert!(
        rendered.contains("mcp.authorization docs grant=device_authorization state=device_pending")
    );
    assert!(rendered.contains("reason=mcp.authorization.device_pending"));
    assert!(rendered.contains("next_action=mcp authorization-status docs"));
    for sentinel in [
        "USER_CODE_M3_SENTINEL",
        "ACCESS_TOKEN_M3_SENTINEL",
        "REFRESH_TOKEN_M3_SENTINEL",
        "CLIENT_SECRET_M3_SENTINEL",
        "RAW_BODY_M3_SENTINEL",
    ] {
        assert!(!rendered.contains(sentinel));
        assert!(!format!("{status:?}").contains(sentinel));
    }
}

#[test]
fn tui_renders_mcp_pkce_authorization_status_without_secret_material() {
    let status = zen_agent_tui::client::McpAuthorizationSnapshot {
        server_id: "docs".to_owned(),
        state: "device_pending".to_owned(),
        reason_code: "mcp.authorization.pkce_required".to_owned(),
        job_id: "pkce-job-7".to_owned(),
        job_state: "pending".to_owned(),
        next_action: "mcp authorization-status docs".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "authorization_code_pkce".to_owned(),
        binding_digest: "sha256:abc".to_owned(),
    };

    let rendered = zen_agent_tui::ui::render_mcp_authorization_for_test(&status);

    assert!(rendered.contains("grant=authorization_code_pkce"));
    assert!(rendered.contains("job_state=pending"));
    assert!(rendered.contains("binding=sha256:abc"));
    assert!(rendered.contains("next_action=mcp authorization-status docs"));
    assert!(rendered.contains("redaction=REDACTED"));
    for sentinel in [
        "PKCE_VERIFIER_SENTINEL",
        "PKCE_CODE_SENTINEL",
        "PKCE_STATE_SENTINEL",
        "PKCE_NONCE_SENTINEL",
        "ACCESS_TOKEN_SENTINEL",
        "REFRESH_TOKEN_SENTINEL",
    ] {
        assert!(!rendered.contains(sentinel));
        assert!(!format!("{status:?}").contains(sentinel));
    }
}

#[test]
fn tui_renders_mcp_pkce_authorization_sse_next_action_without_secret_material() {
    let status = zen_agent_tui::client::McpAuthorizationSnapshot {
        server_id: "docs_sse".to_owned(),
        state: "device_pending".to_owned(),
        reason_code: "mcp.authorization.pkce_callback_pending".to_owned(),
        job_id: "pkce-sse-job-7".to_owned(),
        job_state: "pending".to_owned(),
        next_action: "mcp authorization-status docs_sse; then mcp check docs_sse".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "authorization_code_pkce".to_owned(),
        binding_digest: "sha256:pkce-sse-binding".to_owned(),
    };

    let rendered = zen_agent_tui::ui::render_mcp_authorization_for_test(&status);

    assert!(rendered.contains("mcp.authorization docs_sse"));
    assert!(rendered.contains("grant=authorization_code_pkce"));
    assert!(rendered.contains("job_state=pending"));
    assert!(rendered.contains("binding=sha256:pkce-sse-binding"));
    assert!(rendered.contains("next_action=mcp authorization-status docs_sse"));
    assert!(rendered.contains("mcp check docs_sse"));
    assert!(rendered.contains("redaction=REDACTED"));
    for sentinel in [
        "PKCE_VERIFIER_SENTINEL",
        "PKCE_CODE_SENTINEL",
        "PKCE_STATE_SENTINEL",
        "PKCE_NONCE_SENTINEL",
        "code=PKCE_CODE_SENTINEL",
        "ACCESS_TOKEN_SENTINEL",
        "REFRESH_TOKEN_SENTINEL",
        "RAW_SSE_EVENT_M2_SENTINEL",
        "Bearer ",
    ] {
        assert!(!rendered.contains(sentinel));
        assert!(!format!("{status:?}").contains(sentinel));
    }
}

#[test]
fn tui_client_runtime_rendering_remains_service_owned() {
    let client_source = include_str!("../src/client.rs");

    assert!(!client_source.contains("Command::new(\"node\""));
    assert!(!client_source.contains("Command::new(\"python\""));
    assert!(!client_source.contains("std::env::var("));
    assert!(!client_source.contains("where.exe"));
    assert!(!client_source.contains("which("));
}

#[test]
fn tui_renders_managed_runtime_status_from_service_snapshot() {
    let snapshots = vec![zen_agent_tui::client::ManagedRuntimeStatusSnapshot {
        runtime_kind: "node".to_owned(),
        enabled: true,
        required_version: "22.x".to_owned(),
        resolution_state: "ready".to_owned(),
        resolution_source: "managed_cache".to_owned(),
        reason_code: "runtime.ready".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        path_label: Some("managed-cache".to_owned()),
        cache_key: Some("runtime-node/windows-x64/22.x".to_owned()),
        checksum_state: Some("verified".to_owned()),
        download_source_label: Some("fixture://node/v22.11.0".to_owned()),
        operator_hint: None,
        side_effects: "none".to_owned(),
        latest_bootstrap_state: Some("ready".to_owned()),
        latest_bootstrap_reason_code: Some("runtime.ready".to_owned()),
        latest_bootstrap_source: Some("managed_cache".to_owned()),
        latest_bootstrap_cache_key: Some("runtime-node/windows-x64/22.x".to_owned()),
        latest_bootstrap_checksum_state: Some("verified".to_owned()),
        latest_bootstrap_download_source_label: Some("fixture://node/v22.11.0".to_owned()),
        latest_bootstrap_path_label: Some("managed-cache".to_owned()),
    }];

    let rendered = zen_agent_tui::ui::render_managed_runtime_statuses_for_test(&snapshots);

    assert!(rendered.contains("runtime node"));
    assert!(rendered.contains("required=22.x"));
    assert!(rendered.contains("state=ready"));
    assert!(rendered.contains("source=managed_cache"));
    assert!(rendered.contains("reason=runtime.ready"));
    assert!(rendered.contains("side_effects=none"));
    assert!(rendered.contains("latest_bootstrap=state:ready"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));
}

#[test]
fn tui_renders_source_policy_from_service_snapshot() {
    let policies = vec![zen_agent_tui::client::RuntimeSourcePolicySnapshot {
        policy_id: "runtime-source-default".to_owned(),
        enabled: true,
        offline_mode: false,
        rules: vec![zen_agent_tui::client::RuntimeSourcePolicyRuleSnapshot {
            source_label: "mirror:fixture".to_owned(),
            url_prefix: "fixture://".to_owned(),
            required_checksum: true,
            supported_platforms: vec!["windows-x64".to_owned()],
        }],
    }];

    let rendered = zen_agent_tui::ui::render_runtime_source_policies_for_test(&policies);

    assert!(rendered.contains("runtime-source-default"));
    assert!(rendered.contains("offline=false"));
    assert!(rendered.contains("mirror:fixture"));
    assert!(rendered.contains("checksum=true"));
    assert!(rendered.contains("windows-x64"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));
}

#[test]
fn tui_renders_dependency_preparation_from_service_snapshot() {
    let status = zen_agent_tui::client::DependencyPreparationSnapshot {
        manager: "pip".to_owned(),
        state: "missing".to_owned(),
        reason_code: "dependency.prepare.missing".to_owned(),
        manifest_path_label: "requirements.txt".to_owned(),
        lockfile_path_label: None,
        dependency_root_label: Some(".venv".to_owned()),
        operator_hint: Some("create proposal".to_owned()),
    };
    let proposal = zen_agent_tui::client::DependencyPreparationProposalSnapshot {
        proposal_id: "dependency-prepare-pip-requirements.txt".to_owned(),
        manager: "pip".to_owned(),
        state: "proposal_ready".to_owned(),
        reason_code: "dependency.prepare.proposal_ready".to_owned(),
        command: Some(
            zen_agent_tui::client::DependencyPreparationCommandPreviewSnapshot {
                executable: "pip".to_owned(),
                args: vec![
                    "install".to_owned(),
                    "-r".to_owned(),
                    "requirements.txt".to_owned(),
                ],
                working_dir_label: ".".to_owned(),
            },
        ),
        workspace_impact_summary: "Would prepare pip dependencies.".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval: true,
        run_policy: "disabled".to_owned(),
        review_decision: None,
    };
    let run = zen_agent_tui::client::DependencyPreparationRunResult {
        proposal_id: proposal.proposal_id.clone(),
        state: "policy_blocked".to_owned(),
        reason_code: "dependency.prepare.run_disabled".to_owned(),
        message: "Dependency preparation run is disabled in v0.7.9-M2.".to_owned(),
    };

    let rendered = zen_agent_tui::ui::render_dependency_preparation_for_test(
        &status,
        Some(&proposal),
        Some(&run),
    );

    assert!(rendered.contains("manager=pip state=missing"));
    assert!(rendered.contains("manifest=requirements.txt"));
    assert!(rendered.contains("command=pip install -r requirements.txt"));
    assert!(rendered.contains("run_policy=disabled"));
    assert!(rendered.contains("dependency.prepare.run_disabled"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));

    let client_source = include_str!("../src/client.rs");
    assert!(!client_source.contains("std::env::var("));
    assert!(!client_source.contains("which("));
    assert!(!client_source.contains("where.exe"));
    assert!(!client_source.contains("Command::new(\"npm\""));
    assert!(!client_source.contains("Command::new(\"pip\""));
}

#[test]
fn tui_renders_runtime_cache_lifecycle_from_service_snapshot() {
    let entry = zen_agent_tui::client::RuntimeCacheEntrySnapshot {
        runtime_kind: "node".to_owned(),
        cache_key: "runtime-node/test-platform/22.x".to_owned(),
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        manifest_status: "present".to_owned(),
        verification_state: Some("verified".to_owned()),
        checksum_state: Some("verified".to_owned()),
        source_label: Some("mirror:fixture".to_owned()),
        path_label: "managed-cache".to_owned(),
        reason_code: "runtime.cache.checksum_verified".to_owned(),
        operator_hint: None,
    };
    let proposal = zen_agent_tui::client::RuntimeCachePruneProposalSnapshot {
        proposal_id: "runtime-cache-prune-1".to_owned(),
        dry_run: true,
        entries: vec![entry.clone()],
        reason_code: "runtime.cache.cleanup_proposed".to_owned(),
        requires_operator_intent: true,
    };
    let cleanup = zen_agent_tui::client::RuntimeCacheCleanupEvidenceSnapshot {
        proposal_id: proposal.proposal_id.clone(),
        applied: false,
        deleted_cache_keys: Vec::new(),
        skipped_cache_keys: vec![entry.cache_key.clone()],
        reason_code: "runtime.cache.cleanup_noop".to_owned(),
        operator_hint: Some("Cleanup requires explicit operator intent.".to_owned()),
    };

    let rendered = format!(
        "{}{}{}",
        zen_agent_tui::ui::render_runtime_cache_entries_for_test(&[entry]),
        zen_agent_tui::ui::render_runtime_cache_prune_proposal_for_test(&proposal),
        zen_agent_tui::ui::render_runtime_cache_cleanup_for_test(&cleanup),
    );

    assert!(rendered.contains("runtime cache runtime-node/test-platform/22.x"));
    assert!(rendered.contains("manifest=present"));
    assert!(rendered.contains("verification=verified"));
    assert!(rendered.contains("runtime.cache.checksum_verified"));
    assert!(rendered.contains("dry_run=true"));
    assert!(rendered.contains("requires_operator_intent=true"));
    assert!(rendered.contains("applied=false"));
    assert!(rendered.contains("skipped=runtime-node/test-platform/22.x"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));

    let client_source = include_str!("../src/client.rs");
    assert!(!client_source.contains("std::fs::read_to_string"));
    assert!(!client_source.contains("std::fs::remove_dir_all"));
    assert!(!client_source.contains("Command::new(\"rm\""));
    assert!(!client_source.contains("Remove-Item"));
    assert!(!client_source.contains("which("));
    assert!(!client_source.contains("where.exe"));
}

#[test]
fn tui_renders_executable_lifecycle_snapshot() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        tool_diagnostics: Some(zen_agent_tui::client::ToolDiagnosticsSnapshot {
            registered_tool_count: 1,
            visible_tool_count: 0,
            conflict_count: 0,
            toolsets: vec![],
            tools: vec![],
            conflicts: vec![],
            executable_sources: vec![zen_agent_tui::client::ExecutableSourceDiagnosticsSnapshot {
                source_kind: "skill_package.local".to_owned(),
                source_id: "local-echo-tool".to_owned(),
                source_version: "0.1.0".to_owned(),
                display_name: "Local Echo".to_owned(),
                enabled: true,
                state: "degraded".to_owned(),
                reason_code: "executable_source.lifecycle.runtime_degraded".to_owned(),
                trust_policy_ref: Some("trust.skill.local-echo".to_owned()),
                required_sandbox_capabilities: vec!["local_process".to_owned()],
                requires_approval_count: 1,
                tool_count: 1,
                normalized_tool_names: vec!["skill.local_echo.run".to_owned()],
                required_env_names: vec!["SKILL_TOKEN".to_owned()],
                required_config_keys: vec!["skill.echo.mode".to_owned()],
                conflict_tool_names: vec![],
                conflict_source_names: vec![],
                next_action: Some(
                    "Recover after fixing the manifest or disable the source.".to_owned(),
                ),
                lifecycle_state: "degraded".to_owned(),
                latest_lifecycle_reason_code: "executable_source.lifecycle.runtime_degraded"
                    .to_owned(),
                latest_lifecycle_reason: "manifest missing".to_owned(),
                recoverable: true,
                rollback_posture: "evidence_only".to_owned(),
                latest_runtime_kind: String::new(),
                latest_runtime_source: String::new(),
                latest_runtime_state: String::new(),
                latest_runtime_version: String::new(),
                latest_runtime_path_label: String::new(),
                latest_runtime_reason_code: String::new(),
            }],
            mcp_runtime: None,
        }),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_tool_diagnostics_for_test(&snapshot);

    assert!(rendered.contains("executable.lifecycle: sources=1 recoverable=1"));
    assert!(rendered.contains("local-echo-tool skill_package.local state=degraded"));
    assert!(rendered.contains("lifecycle=degraded"));
    assert!(rendered.contains("recoverable=true"));
    assert!(rendered.contains("rollback=evidence_only"));
    assert!(rendered.contains("latest_lifecycle=executable_source.lifecycle.runtime_degraded"));
    assert!(!rendered.contains("SKILL_TOKEN_VALUE"));
}

#[test]
fn tui_status_includes_m3_evidence_counts() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        local_ecosystem: Some(zen_agent_tui::client::LocalEcosystemSnapshot {
            ecosystem_ready: false,
            source_count: 2,
            visible_tool_count: 1,
            hidden_tool_count: 1,
            mcp_server_count: 1,
            degraded_count: 1,
            sources: vec![zen_agent_tui::client::EcosystemSourceSnapshot {
                source_id: "skill.local-echo".to_owned(),
                display_name: "Local Echo".to_owned(),
                source_kind: "skill_package.local".to_owned(),
                state: "degraded".to_owned(),
                reason_code: "executable_source.lifecycle.runtime_degraded".to_owned(),
                lifecycle_state: "degraded".to_owned(),
                rollback_posture: "evidence_only".to_owned(),
                recoverable: true,
                next_actions: vec!["Recover after fixing the manifest.".to_owned()],
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_tool_diagnostics_for_test(&snapshot);

    assert!(rendered.contains("ecosystem: sources=2 visible=1 hidden=1"));
    assert!(rendered.contains("degraded=1"));
    assert!(rendered.contains("lifecycle=degraded"));
    assert!(rendered.contains("recoverable=true"));
    assert!(rendered.contains("rollback=evidence_only"));
    assert!(rendered.contains("next_action=Recover after fixing the manifest."));
}

#[test]
fn tui_renders_local_ecosystem_diagnostics() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        local_ecosystem: Some(zen_agent_tui::client::LocalEcosystemSnapshot {
            ecosystem_ready: false,
            source_count: 1,
            visible_tool_count: 0,
            hidden_tool_count: 1,
            side_effects: "none".to_owned(),
            sources: vec![zen_agent_tui::client::EcosystemSourceSnapshot {
                source_id: "mcp.docs".to_owned(),
                display_name: "Docs MCP".to_owned(),
                source_kind: "mcp.stdio".to_owned(),
                state: "trust_blocked".to_owned(),
                reason_code: "ecosystem.source.trust.blocked".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 160, 80);
    assert!(rendered.contains("ecosystem: sources=1 visible=0 hidden=1"));
    assert!(rendered.contains("side_effects=none"));
    assert!(rendered.contains("mcp.docs"));
}

#[test]
fn tui_renders_channel_status_panel() {
    let channels = vec![zen_agent_tui::client::ChannelSnapshot {
        adapter_id: "email.default".to_owned(),
        kind: "EMAIL".to_owned(),
        state: "DISABLED".to_owned(),
        risk_class: "ASYNC_PERSONAL".to_owned(),
        capabilities: vec!["INBOUND_TEXT".to_owned()],
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    }];
    let rendered = zen_agent_tui::ui::render_channel_status_for_test(&channels);
    assert!(rendered.contains("email.default"));
    assert!(rendered.contains("DISABLED"));
}

#[test]
fn tui_renders_feishu_check_snapshot_fixture_without_proto_mapping() {
    let snapshot = zen_agent_tui::client::FeishuCheckSnapshot {
        adapter_id: "feishu.default".to_owned(),
        state: "blocked".to_owned(),
        reason_code: "channel.feishu.delivery.network_egress_denied".to_owned(),
        transport: "http".to_owned(),
        endpoint_host_summary: "open.feishu.cn".to_owned(),
        credential_ref_summary: vec!["app_id ref:present".to_owned()],
        trust_posture: "trusted".to_owned(),
        network_egress_posture: "blocked".to_owned(),
        redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
        message: Some("network policy blocked".to_owned()),
        checked_at: "2026-05-28T00:00:00Z".to_owned(),
    };

    assert_eq!(snapshot.adapter_id, "feishu.default");
    assert_eq!(
        snapshot.reason_code,
        "channel.feishu.delivery.network_egress_denied"
    );
    assert_eq!(snapshot.transport, "http");
    assert_eq!(snapshot.network_egress_posture, "blocked");
    assert_eq!(
        snapshot.redaction_marker,
        "redacted:feishu-transport-check:v1"
    );
}

#[test]
fn tui_renders_feishu_readiness_and_latest_check() {
    let channels = vec![zen_agent_tui::client::ChannelSnapshot {
        adapter_id: "feishu.default".to_owned(),
        kind: "FEISHU".to_owned(),
        state: "READY".to_owned(),
        risk_class: "ASYNC_WORKSPACE".to_owned(),
        capabilities: vec!["OUTBOUND_TEXT".to_owned()],
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    }];
    let check = feishu_check_fixture();

    let rendered = zen_agent_tui::ui::render_channel_status_with_feishu_check_for_test(
        &channels,
        Some(&check),
    );

    assert!(rendered.contains("feishu.default"));
    assert!(rendered.contains("FEISHU"));
    assert!(rendered.contains("readiness=ready"));
    assert!(rendered.contains("latest_reason=channel.feishu.delivery.ready"));
    assert!(rendered.contains("trust=trusted"));
    assert!(rendered.contains("network=allowed"));
}

#[test]
fn tui_renders_feishu_delivery_attempt_reason_and_payload_hash() {
    let attempts = vec![zen_agent_tui::client::ChannelDeliveryAttemptSnapshot {
        delivery_attempt_id: "attempt-feishu-1".to_owned(),
        egress_event_id: "egress-1".to_owned(),
        state: "DEGRADED".to_owned(),
        details: "feishu delivery degraded".to_owned(),
        retry_count: 2,
        max_attempts: 3,
        next_attempt_at: String::new(),
        last_error: "channel.feishu.delivery.schema_mismatch".to_owned(),
        terminal_reason: "channel.feishu.delivery.schema_mismatch".to_owned(),
        adapter_payload_hash: "sha256:abc123".to_owned(),
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    }];

    let rendered = zen_agent_tui::ui::render_channel_delivery_attempts_for_test(&attempts);

    assert!(rendered.contains("DEGRADED"));
    assert!(rendered.contains("2/3"));
    assert!(rendered.contains("channel.feishu.delivery.schema_mismatch"));
    assert!(rendered.contains("sha256:abc123"));
}

#[test]
fn tui_feishu_rendering_does_not_show_secret_values() {
    let mut check = feishu_check_fixture();
    check.credential_ref_summary = vec!["app_secret_ref:FEISHU_APP_SECRET".to_owned()];
    check.message = Some("tenant token resolved inside adapter".to_owned());

    let rendered = zen_agent_tui::ui::render_feishu_check_for_test(&check);

    assert!(rendered.contains("FEISHU_APP_SECRET"));
    assert!(rendered.contains("redacted:feishu-transport-check:v1"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("fixture-app-secret"));
    assert!(!rendered.contains("Bearer "));
}

#[test]
fn tui_renders_channel_review_diagnostics_panel() {
    let diagnostics = vec![zen_agent_tui::client::ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: "diag-1".to_owned(),
        adapter_id: "email.default".to_owned(),
        external_message_id: "mail-1".to_owned(),
        external_thread_id: "subject:review".to_owned(),
        external_user_id: "sender@example.com".to_owned(),
        binding_state: "REVIEW_NEEDED".to_owned(),
        duplicate_reason: String::new(),
        out_of_order_reason: String::new(),
        attachment_skipped_reason: "unsupported attachment".to_owned(),
        payload_hash: "hash-1".to_owned(),
        cursor: "cursor-1".to_owned(),
        received_at: "2026-05-14T00:00:00Z".to_owned(),
        normalized_at: "2026-05-14T00:00:01Z".to_owned(),
        binding_decision_id: "decision-1".to_owned(),
    }];
    let rendered = zen_agent_tui::ui::render_channel_ingress_diagnostics_for_test(&diagnostics);
    assert!(rendered.contains("mail-1"));
    assert!(rendered.contains("REVIEW_NEEDED"));
}

#[test]
fn tui_renders_channel_delivery_retry_diagnostics_panel() {
    let attempts = vec![zen_agent_tui::client::ChannelDeliveryAttemptSnapshot {
        delivery_attempt_id: "attempt-1".to_owned(),
        egress_event_id: "egress-1".to_owned(),
        state: "RETRY_SCHEDULED".to_owned(),
        details: "".to_owned(),
        retry_count: 1,
        max_attempts: 3,
        next_attempt_at: "2026-05-14T00:00:00Z".to_owned(),
        last_error: "render failed: simulated adapter failure".to_owned(),
        terminal_reason: String::new(),
        adapter_payload_hash: String::new(),
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    }];
    let rendered = zen_agent_tui::ui::render_channel_delivery_attempts_for_test(&attempts);
    assert!(rendered.contains("RETRY_SCHEDULED"));
    assert!(rendered.contains("1/3"));
    assert!(rendered.contains("render failed"));
}

fn feishu_check_fixture() -> zen_agent_tui::client::FeishuCheckSnapshot {
    zen_agent_tui::client::FeishuCheckSnapshot {
        adapter_id: "feishu.default".to_owned(),
        state: "ready".to_owned(),
        reason_code: "channel.feishu.delivery.ready".to_owned(),
        transport: "http".to_owned(),
        endpoint_host_summary: "open.feishu.cn".to_owned(),
        credential_ref_summary: vec!["app_id ref:present".to_owned()],
        trust_posture: "trusted".to_owned(),
        network_egress_posture: "allowed".to_owned(),
        redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
        message: Some("check ready".to_owned()),
        checked_at: "2026-05-28T00:00:00Z".to_owned(),
    }
}

#[test]
fn tui_renders_stewardship_status_panel() {
    let goals = vec![zen_agent_tui::client::StewardshipGoalSnapshot {
        goal_id: "goal-1".to_owned(),
        title: "Track reply".to_owned(),
        state: "ACTIVE".to_owned(),
        success_criteria: "Draft after reply.".to_owned(),
        stewardship_scope: "Draft only.".to_owned(),
    }];
    let follow_ups = vec![zen_agent_tui::client::FollowUpTaskSnapshot {
        follow_up_task_id: "follow-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        session_id: "session-1".to_owned(),
        action_summary: "Prepare draft".to_owned(),
        state: "READY".to_owned(),
        ready_reason: "TIME trigger fired".to_owned(),
        cancel_reason: String::new(),
    }];
    let triggers = vec![zen_agent_tui::client::WatchTriggerSnapshot {
        watch_trigger_id: "trigger-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        follow_up_task_id: "follow-1".to_owned(),
        kind: "CHANNEL_MESSAGE".to_owned(),
        state: "FIRED".to_owned(),
        due_at: String::new(),
        channel_adapter_id: "email.default".to_owned(),
        external_thread_id: "subject:renewal".to_owned(),
        task_id: String::new(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        next_due_at: "2026-05-18T09:00:00Z".to_owned(),
        scheduler_gate_policy: "NORMAL".to_owned(),
        run_count: 1,
        fire_reason: "CHANNEL_MESSAGE trigger fired: message=mail-1".to_owned(),
        cancel_reason: String::new(),
        ..Default::default()
    }];
    let rendered =
        zen_agent_tui::ui::render_stewardship_status_for_test(&goals, &follow_ups, &triggers);
    assert!(rendered.contains("Track reply"));
    assert!(rendered.contains("READY"));
    assert!(rendered.contains("CHANNEL_MESSAGE"));
    assert!(rendered.contains("mail-1"));
    assert!(rendered.contains("DAILY 09:00"));
    assert!(rendered.contains("NORMAL"));
}

#[test]
fn tui_renders_schedule_intents_panel() {
    let intents = vec![zen_agent_tui::client::ScheduleIntentSnapshot {
        schedule_intent_id: "sched-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        action_summary: "daily report".to_owned(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        timezone: "UTC".to_owned(),
        next_due_at: "2026-05-18T09:00:00Z".to_owned(),
        state: "PENDING_REVIEW".to_owned(),
        review_state: "PENDING_REVIEW".to_owned(),
        required_autonomy_level: "DRAFT_ONLY".to_owned(),
        watch_trigger_created: false,
        ..Default::default()
    }];
    let rendered = zen_agent_tui::ui::render_schedule_intents_to_string(&intents, 180, 20);
    assert!(rendered.contains("pending=1"));
    assert!(rendered.contains("DAILY 09:00"));
    assert!(rendered.contains("next_due=2026-05-18T09:00:00Z"));
    assert!(rendered.contains("review=PENDING_REVIEW"));
    assert!(rendered.contains("watch_trigger_created=false"));
}

#[test]
fn tui_renders_memory_evidence_panel() {
    let chunks = vec![zen_agent_tui::client::MemoryEvidenceSnapshot {
        chunk_id: "mev:test".to_owned(),
        workspace_id: "default".to_owned(),
        normalized_content: "bounded projection about hello".to_owned(),
        chunk_index: 0,
        score: 80,
        lifecycle_state: "ADMITTED".to_owned(),
        review_state: "ACCEPTED".to_owned(),
        provenance: zen_agent_tui::client::MemoryEvidenceProvenanceSnapshot {
            source_kind: "TOOL_OUTPUT_PROJECTION".to_owned(),
            source_identity: "tool-output:call-1".to_owned(),
            source_session_id: "session-1".to_owned(),
            source_task_id: "task-1".to_owned(),
            source_goal_id: String::new(),
        },
    }];
    let rendered = zen_agent_tui::ui::render_memory_evidence_for_test(&chunks, 120, 12);
    assert!(rendered.contains("Memory Evidence"));
    assert!(rendered.contains("mev:test"));
    assert!(rendered.contains("TOOL_OUTPUT_PROJECTION"));
}

#[test]
fn tui_renders_autonomy_status_panel() {
    let scopes = vec![zen_agent_tui::client::DelegationScopeSnapshot {
        delegation_scope_id: "scope-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
        allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
        allowed_tools: vec![],
        allowed_channels: vec!["email".to_owned()],
        state: "ACTIVE".to_owned(),
        grant_reason: "operator grant".to_owned(),
        revoke_reason: String::new(),
    }];
    let audits = vec![zen_agent_tui::client::AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: "audit-1".to_owned(),
        workspace_id: "workspace-a".to_owned(),
        event_kind: "DECISION_RECORDED".to_owned(),
        delegation_scope_id: String::new(),
        decision_kind: "ALLOWED".to_owned(),
        action_kind: "DRAFT_RESPONSE".to_owned(),
        reason: "scope matched".to_owned(),
        evidence: "goal=goal-1".to_owned(),
    }];
    let rendered =
        zen_agent_tui::ui::render_autonomy_status_for_test("SCOPED_AUTO_ACTION", &scopes, &audits);
    assert!(rendered.contains("SCOPED_AUTO_ACTION"));
    assert!(rendered.contains("DECISION_RECORDED"));
    assert!(rendered.contains("workspace-a"));
}

#[test]
fn tui_renders_skill_candidate_review_queue() {
    let rendered = zen_agent_tui::ui::render_skill_candidate_queue_to_string(
        &[zen_agent_tui::client::SkillCandidateSnapshot {
            skill_candidate_id: "candidate-1".to_owned(),
            dedupe_key: "skill-candidate:task_pattern:concise-plan-validation:LOW".to_owned(),
            title: "Concise implementation planning workflow".to_owned(),
            rationale: "Repeated successful tasks asked for concise plans.".to_owned(),
            proposed_blocks: vec![zen_agent_tui::client::SkillCandidateContentBlockSnapshot {
                title: "Workflow".to_owned(),
                content: "Prefer concise plans with focused validation.".to_owned(),
            }],
            source_links: vec![zen_agent_tui::client::SkillCandidateSourceSnapshot {
                source_kind: "EXPERIENCE_RECORD".to_owned(),
                source_id: "experience-1".to_owned(),
            }],
            risk_label: "LOW".to_owned(),
            state: "NEEDS_REVIEW".to_owned(),
            confidence: 75,
            review_decision: None,
        }],
        120,
        16,
    );

    assert!(rendered.contains("Skill candidates"));
    assert!(rendered.contains("NEEDS_REVIEW"));
    assert!(rendered.contains("LOW"));
    assert!(rendered.contains("Concise implementation planning workflow"));
}

#[test]
fn tui_renders_learning_intent_review_queue() {
    let rendered = zen_agent_tui::ui::render_learning_intents_to_string(
        &[zen_agent_tui::client::LearningIntentSnapshot {
            learning_intent_id: "intent-1".to_owned(),
            workspace_id: "default".to_owned(),
            kind: "PROFILE_FACT_UPDATE".to_owned(),
            proposed_content: "Prefer concise implementation plans.".to_owned(),
            confidence: 88,
            risk_label: "LOW".to_owned(),
            dedupe_key: "profile:preference.output.concise_plans".to_owned(),
            review_state: "PENDING_REVIEW".to_owned(),
            source_session_id: "session-1".to_owned(),
            source_task_id: "task-1".to_owned(),
            source_goal_id: String::new(),
            source_links: vec![zen_agent_tui::client::LearningIntentSourceSnapshot {
                source_kind: "TASK".to_owned(),
                source_id: "task-1".to_owned(),
            }],
            route_result: None,
        }],
        140,
        16,
    );

    assert!(rendered.contains("Learning intents"));
    assert!(rendered.contains("pending=1"));
    assert!(rendered.contains("PROFILE_FACT_UPDATE"));
    assert!(rendered.contains("PENDING_REVIEW"));
    assert!(rendered.contains("confidence=88"));
    assert!(rendered.contains("task-1"));
}

#[test]
fn tui_renders_skill_lifecycle_registry() {
    let rendered = zen_agent_tui::ui::render_skill_lifecycle_to_string(
        &[zen_agent_tui::client::SkillRegistryEntrySnapshot {
            skill_registry_entry_id: "entry-1".to_owned(),
            stable_name: "skill.lifecycle.concise-planning".to_owned(),
            display_name: String::new(),
            description: String::new(),
            state: "ACTIVE".to_owned(),
            active_version_id: Some("version-1".to_owned()),
            source_candidate_id: None,
            versions: vec![zen_agent_tui::client::SkillVersionSnapshot {
                skill_version_id: "version-1".to_owned(),
                version: 1,
                rollout_state: "ACTIVE".to_owned(),
                context_titles: vec![],
                usage_count: 3,
                successful_usage_count: 2,
                failed_usage_count: 1,
                operator_correction_count: 0,
                latest_outcome: Some("COMPLETED".to_owned()),
                source_candidate_id: None,
                filesystem_provenance_kind: None,
                filesystem_package_name: None,
                filesystem_package_version: None,
                filesystem_package_path: None,
                filesystem_operator_note: None,
                content_hash: String::new(),
            }],
        }],
        120,
        20,
    );

    assert!(rendered.contains("Skill lifecycle"));
    assert!(rendered.contains("skill.lifecycle.concise-planning"));
    assert!(rendered.contains("ACTIVE"));
    assert!(rendered.contains("usage=3"));
}

#[test]
fn tui_renders_skill_lifecycle_filesystem_provenance() {
    let rendered = zen_agent_tui::ui::render_skill_lifecycle_to_string(
        &[zen_agent_tui::client::SkillRegistryEntrySnapshot {
            skill_registry_entry_id: "entry-1".to_owned(),
            stable_name: "skill.lifecycle.planner".to_owned(),
            display_name: String::new(),
            description: String::new(),
            state: "ACTIVE".to_owned(),
            active_version_id: Some("version-1".to_owned()),
            source_candidate_id: None,
            versions: vec![zen_agent_tui::client::SkillVersionSnapshot {
                skill_version_id: "version-1".to_owned(),
                version: 1,
                rollout_state: "ACTIVE".to_owned(),
                context_titles: vec![],
                usage_count: 0,
                successful_usage_count: 0,
                failed_usage_count: 0,
                operator_correction_count: 0,
                latest_outcome: None,
                source_candidate_id: None,
                filesystem_provenance_kind: Some("IMPORTED_PACKAGE".to_owned()),
                filesystem_package_name: Some("skill.planner".to_owned()),
                filesystem_package_version: Some("0.5.4".to_owned()),
                filesystem_package_path: Some("skills/planner".to_owned()),
                filesystem_operator_note: Some("imported by operator".to_owned()),
                content_hash: "sha256:1234567890abcdef".to_owned(),
            }],
        }],
        160,
        20,
    );

    assert!(rendered.contains("skill.lifecycle.planner"));
    assert!(rendered.contains("v1 ACTIVE"));
    assert!(rendered.contains("fs=IMPORTED_PACKAGE"));
    assert!(rendered.contains("package=skill.planner"));
    assert!(rendered.contains("path=skills/planner"));
    assert!(rendered.contains("hash=sha256:123456"));
    assert!(rendered.contains("export=ready"));
}

#[test]
fn tui_chat_workflow_renders_failed_tool_degradation_after_snapshot_refresh() {
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "ToolCallCompleted"),
        transcript: transcript_snapshot(
            "session-1",
            vec![
                ("user", "please call a failing tool"),
                (
                    "tool",
                    "{\"contract_kind\":\"tool_failed\",\"not_executed\":false}",
                ),
            ],
        ),
        latest_task: Some(task_snapshot("task-1", "FAILED")),
        latest_approval: None,
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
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
        latest_tool_name: "native.echo".to_owned(),
        latest_tool_outcome: "FAILED".to_owned(),
        latest_tool_contract_kind: "tool_failed".to_owned(),
        latest_tool_not_executed: false,
        latest_tool_message: "tool execution failed".to_owned(),
        latest_failure_chain: Some(
            "latest_failure_chain: latest tool: native.echo outcome=FAILED contract=tool_failed"
                .to_owned(),
        ),
        latest_stuck_reason: None,
        latest_recovery_path: None,
        latest_replay_rebuild_source: None,
        profile_context_state: None,
        profile_context_count: None,
    };

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 160, 30);

    assert!(rendered.contains("latest tool"));
    assert!(rendered.contains("tool_failed"));
    assert!(rendered.contains("latest_failure_chain"));
}

#[test]
fn tui_profile_dashboard_renders_active_profile_fact() {
    let rendered = zen_agent_tui::ui::render_profile_dashboard_to_string(
        &[zen_agent_tui::client::ProfileFactSnapshot {
            profile_fact_id: "profile-1".to_owned(),
            profile_key: "preference.output.concise_plans".to_owned(),
            workspace_id: None,
            kind: "PREFERENCE".to_owned(),
            scope: "USER".to_owned(),
            state: "ACTIVE".to_owned(),
            value: "Prefer concise implementation plans.".to_owned(),
            explanation: "Derived from repeated concise plan requests.".to_owned(),
            confidence: 75,
            stable_evidence_count: 2,
            source_experience_ids: vec!["experience-1".to_owned(), "experience-2".to_owned()],
            disabled_reason: None,
        }],
        120,
        20,
    );

    assert!(rendered.contains("Profile"));
    assert!(rendered.contains("preference.output.concise_plans"));
    assert!(rendered.contains("ACTIVE"));
}

#[test]
fn tui_chat_workflow_renders_profile_context_signal() {
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "AssistantTurnCompleted"),
        transcript: transcript_snapshot(
            "session-1",
            vec![("user", "hello"), ("assistant", "stub-echo: hello")],
        ),
        latest_task: Some(task_snapshot("task-1", "COMPLETED")),
        latest_approval: None,
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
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
        profile_context_state: Some("OK".to_owned()),
        profile_context_count: Some(1),
    };

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 120, 30);

    assert!(rendered.contains("profile: OK 1"));
}

#[test]
fn tui_task_diagnostics_renders_explainability_summaries() {
    let snapshot = zen_agent_tui::client::TaskDiagnosticsSnapshot {
        task: task_snapshot("task-1", "WAITING_APPROVAL"),
        latest_approval: Some(approval_snapshot("approval-1", "PENDING")),
        background_jobs: vec![],
        tool_calls: vec![],
        task_events: vec![],
        channel_prompt_evidence: None,
        draft_follow_up_resume: None,
        latest_failure_chain: String::new(),
        latest_stuck_reason: "latest_stuck_reason: waiting_approval approval_state=PENDING"
            .to_owned(),
        latest_recovery_path: String::new(),
        latest_replay_rebuild_source: String::new(),
    };

    let rendered = zen_agent_tui::ui::render_task_diagnostics_to_string(&snapshot, 160, 30);

    assert!(rendered.contains("latest_stuck_reason: waiting_approval approval_state=PENDING"));
}

#[test]
fn tui_chat_screen_renders_normalized_provider_error_contract() {
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "ProviderErrorClassified"),
        transcript: transcript_snapshot(
            "session-1",
            vec![("user", "hello"), ("assistant", "stub-error")],
        ),
        latest_task: Some(task_snapshot("task-1", "FAILED")),
        latest_approval: None,
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
        memory_write_state: None,
        recovery_projection_state: None,
        latest_compression_summary: None,
        latest_provider_error_category: Some("timeout".to_owned()),
        latest_provider_error_message: Some("provider request timed out".to_owned()),
        latest_provider_error_provider: Some("openai-compatible".to_owned()),
        latest_provider_error_model: Some("qwen2.5-coder".to_owned()),
        latest_provider_error_note: Some(
            "Retry or increase timeout_secs if the provider is healthy.".to_owned(),
        ),
        active_provider: Some("openai-compatible".to_owned()),
        active_model: Some("qwen2.5-coder".to_owned()),
        active_streaming_state: Some("supported".to_owned()),
        active_streaming_unsupported_reason: None,
        active_tool_calls_state: Some("supported".to_owned()),
        active_tool_calls_unsupported_reason: None,
        active_max_context_units: Some(32_000),
        latest_tool_name: String::new(),
        latest_tool_outcome: String::new(),
        latest_tool_contract_kind: String::new(),
        latest_tool_not_executed: false,
        latest_tool_message: String::new(),
        latest_failure_chain: Some(
            "latest_failure_chain: provider_error: timeout provider=openai-compatible model=qwen2.5-coder note=Retry or increase timeout_secs if the provider is healthy."
                .to_owned(),
        ),
        latest_stuck_reason: Some("latest_stuck_reason: task_state=FAILED".to_owned()),
        latest_recovery_path: None,
        latest_replay_rebuild_source: None,
        profile_context_state: None,
        profile_context_count: None,
    };

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 160, 30);
    assert!(rendered.contains("provider_error"));
    assert!(rendered.contains("qwen2.5-coder"));
    assert!(rendered.contains("timeout_secs"));
}

#[test]
fn tui_chat_state_reduces_tool_completed_contract() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 3,
        event_type: "ToolCallCompleted".to_owned(),
        payload_json: r#"{"tool_call_id":"tool-1","task_id":"task-1","tool_name":"native.fs.write","outcome":"FAILED","output_json":"{\"contract_kind\":\"tool_failed\",\"not_executed\":false,\"message\":\"tool execution failed\"}"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 3,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });

    assert!(state
        .latest_tool_activity
        .iter()
        .any(|line| line.contains("native.fs.write FAILED tool_failed")));
}

#[test]
fn tui_interactive_chat_surface_renders_composer_stream_and_controls() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.composer.clear();
    state.composer.insert_str("hello");
    state.transcript_lines = vec!["user: hello".to_owned()];
    state.assistant_stream_text = "streaming reply".to_owned();
    state.latest_task_id = Some("task-1".to_owned());
    state.latest_task_state = Some("RUNNING".to_owned());
    state.latest_approval_request_id = Some("approval-1".to_owned());
    state.latest_approval_state = Some("PENDING".to_owned());
    state.latest_context_signal = Some("WARN 7200/8000".to_owned());
    state.latest_memory_signal = Some("recall OK 3 | write DEGRADED".to_owned());
    state.latest_recovery_signal = Some("PERSISTED threshold_exceeded through=17".to_owned());
    state.consumed_tool_units = 1;
    state.max_tool_units = 12;
    state
        .latest_tool_activity
        .push("ToolCallStarted native.echo".to_owned());

    let rendered = zen_agent_tui::ui::render_interactive_chat_to_string(&state, 120, 32);

    assert!(rendered.contains("session-1"));
    assert!(rendered.contains("user: hello"));
    assert!(rendered.contains("streaming reply"));
    assert!(rendered.contains("hello"));
    assert!(rendered.contains("approval-1"));
    assert!(rendered.contains("PENDING"));
    assert!(rendered.contains("native.echo"));
    assert!(rendered.contains("memory"));
    assert!(rendered.contains("recovery"));
    assert!(rendered.contains("1/12"));
}

#[test]
fn tui_interactive_chat_surface_renders_multiline_composer_and_status() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.composer.clear();
    state.composer.insert_str("line1\nline2\nline3");
    state.status_line = "ready for multiline input".to_owned();

    let rendered = zen_agent_tui::ui::render_interactive_chat_to_string(&state, 120, 32);

    assert!(rendered.contains("composer: line1"));
    assert!(rendered.contains("line2"));
    assert!(rendered.contains("line3"));
    assert!(rendered.contains("status: ready for multiline input"));
}

#[test]
fn tui_interactive_chat_surface_shows_pending_approval_feedback_in_transcript() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 2,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: r#"{"approval_request_id":"approval-1","task_id":"task-1","requested_action":"native.fs.write","reason":"requires approval","command":null,"path":"guess_number.py","workspace_root":"E:/work","sandbox_profile_name":"WORKSPACE_WRITE","estimated_tool_units":1,"risk_reason":"writes file","pattern_key":"native.fs.write:guess_number.py","operator_explanation":"file write requires approval"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 2,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });

    let rendered = zen_agent_tui::ui::render_interactive_chat_to_string(&state, 120, 24);

    assert!(rendered.contains("waiting for approval to write guess_number.py"));
}

#[test]
fn tui_interactive_chat_surface_keeps_latest_transcript_lines_visible() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.transcript_lines = (1..=20)
        .map(|index| format!("user: line-{index:02}"))
        .collect();

    let rendered = zen_agent_tui::ui::render_interactive_chat_to_string(&state, 120, 32);

    assert!(rendered.contains("line-20"));
    assert!(!rendered.contains("line-01"));
}

#[test]
fn tui_interactive_chat_surface_keeps_wrapped_assistant_reply_visible() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.transcript_lines = vec![
        "user: what tools are available".to_owned(),
        "assistant: native.fs.read native.fs.write native.shell.run native.echo these tools are available in the current workspace and can be used for file reads, file writes, shell execution, and echo responses".to_owned(),
        "user: introduce yourself".to_owned(),
    ];

    let rendered = zen_agent_tui::ui::render_interactive_chat_to_string(&state, 100, 20);

    assert!(rendered.contains("native.fs.read"));
    assert!(rendered.contains("introduce yourself"));
}

#[test]
fn tui_interactive_chat_ignores_non_press_char_events() {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());

    zen_agent_tui::handle_interactive_key_event_for_test(
        &mut state,
        KeyEvent {
            code: KeyCode::Char('你'),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        },
    );
    zen_agent_tui::handle_interactive_key_event_for_test(
        &mut state,
        KeyEvent {
            code: KeyCode::Char('你'),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Release,
            state: KeyEventState::NONE,
        },
    );

    assert_eq!(state.composer.display_text(), "你");
}

#[test]
fn chat_screen_renders_m3_context_memory_and_recovery_diagnostics() {
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "AssistantTurnCompleted"),
        transcript: transcript_snapshot(
            "session-1",
            vec![("user", "hello"), ("assistant", "stub-echo: hello")],
        ),
        latest_task: Some(task_snapshot("task-1", "COMPLETED")),
        latest_approval: None,
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: Some("WARN".to_owned()),
        latest_context_used_units: Some(7200),
        latest_context_max_units: Some(8000),
        memory_recall_state: Some("OK".to_owned()),
        memory_recall_count: Some(3),
        latest_memory_recall_summary: Some("limit=12".to_owned()),
        memory_recall_citations: vec![zen_agent_tui::client::MemoryRecallCitationSnapshot {
            memory_id: "memory-1".to_owned(),
            scope: "USER".to_owned(),
            score: 5,
            reason: "content_term_match".to_owned(),
            matched_terms: vec!["concise".to_owned()],
            title: "Output preference".to_owned(),
            updated_at: "2026-06-07T00:00:00Z".to_owned(),
            degraded_reason: None,
        }],
        memory_write_state: Some("DEGRADED".to_owned()),
        recovery_projection_state: Some("PERSISTED".to_owned()),
        latest_compression_summary: Some("threshold_exceeded through=17".to_owned()),
        latest_recovery_path: Some(
            "latest_recovery_path: projection=PERSISTED memory_recall=OK".to_owned(),
        ),
        latest_replay_rebuild_source: Some(
            "latest_replay_rebuild_source: projection=PERSISTED".to_owned(),
        ),
        latest_provider_error_category: None,
        latest_provider_error_message: None,
        latest_provider_error_provider: None,
        latest_provider_error_model: None,
        latest_provider_error_note: None,
        active_provider: Some("stub".to_owned()),
        active_model: Some("stub".to_owned()),
        active_streaming_state: Some("supported".to_owned()),
        active_streaming_unsupported_reason: None,
        active_tool_calls_state: Some("supported".to_owned()),
        active_tool_calls_unsupported_reason: None,
        active_max_context_units: Some(8_000),
        latest_tool_name: String::new(),
        latest_tool_outcome: String::new(),
        latest_tool_contract_kind: String::new(),
        latest_tool_not_executed: false,
        latest_tool_message: String::new(),
        latest_failure_chain: None,
        latest_stuck_reason: None,
        profile_context_state: None,
        profile_context_count: None,
    };
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.latest_context_signal = Some("WARN 7200/8000".to_owned());
    state.latest_memory_signal = Some("recall OK 3 | write DEGRADED".to_owned());
    state.latest_recovery_signal = Some("PERSISTED threshold_exceeded through=17".to_owned());

    let rendered = zen_agent_tui::ui::render_interactive_chat_to_string(&state, 120, 32);
    let workflow = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 120, 30);

    assert!(rendered.contains("memory"));
    assert!(rendered.contains("recovery"));
    assert!(workflow.contains("memory"));
    assert!(workflow.contains("recall_summary limit=12"));
    assert!(workflow.contains("citation memory-1 scope=USER score=5"));
    assert!(workflow.contains("recovery"));
    assert!(workflow.contains("latest_recovery_path: projection=PERSISTED memory_recall=OK"));
    assert!(workflow.contains("latest_replay_rebuild_source: projection=PERSISTED"));
}

#[test]
fn tui_provider_status_smoke() {
    let snapshot = zen_agent_tui::client::ProviderStatusSnapshot {
        provider: "openai-compatible".to_owned(),
        api_format: "openai_compatible".to_owned(),
        configured_tool_name_policy: "passthrough".to_owned(),
        effective_tool_name_policy: "passthrough".to_owned(),
        provider_family: "openai_compatible".to_owned(),
        api_version: None,
        active_model: "qwen2.5-coder".to_owned(),
        base_url: Some("http://127.0.0.1:11434/v1".to_owned()),
        api_key_env: Some("OPENAI_API_KEY".to_owned()),
        timeout_secs: 30,
        streaming: true,
        tool_calls: true,
        max_context_units: Some(32_000),
        unsupported_feature_reason: None,
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "supported".to_owned(),
        tool_calls_unsupported_reason: None,
        runtime_implementation: "taiyi".to_owned(),
        active_route_summary: "anthropic/claude-3-5-sonnet-latest".to_owned(),
        fallback_routes: vec![zen_agent_tui::client::ProviderRouteSummarySnapshot {
            provider: "openai-compatible".to_owned(),
            model: "gpt-4o-mini".to_owned(),
            route_id: "fallback.openai-mini".to_owned(),
            api_format: "openai_compatible".to_owned(),
            streaming_state: "supported".to_owned(),
        }],
        streaming_mode: "stream".to_owned(),
        catalog_validation_state: "not_enforced".to_owned(),
        rollback_hint: "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy".to_owned(),
        latest_provider_check_status: "ready".to_owned(),
        latest_provider_check_reason: "provider.anthropic.check.ready".to_owned(),
        latest_provider_fallback_summary: "none".to_owned(),
        latest_provider_error_category: String::new(),
        latest_provider_error_message: String::new(),
    };

    let rendered = zen_agent_tui::ui::render_provider_status_for_test(&snapshot);

    assert!(rendered.contains("runtime_implementation"));
    assert!(rendered.contains("taiyi"));
    assert!(rendered.contains("active_route"));
    assert!(rendered.contains("anthropic/claude-3-5-sonnet-latest"));
    assert!(rendered.contains("fallback_routes"));
    assert!(rendered.contains("openai-compatible/gpt-4o-mini"));
    assert!(rendered.contains("streaming_mode"));
    assert!(rendered.contains("not_enforced"));
    assert!(rendered.contains("set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy"));
    assert!(rendered.contains("latest_provider_check"));
    assert!(rendered.contains("latest_provider_fallback"));
    assert!(rendered.contains("latest_provider_error"));
    assert!(rendered.contains("openai-compatible"));
    assert!(rendered.contains("qwen2.5-coder"));
    assert!(rendered.contains("streaming"));
    assert!(rendered.contains("tool_calls"));
}

#[test]
fn tui_renders_provider_profile_summary() {
    let rendered = zen_agent_tui::ui::render_provider_profiles_for_test(
        "local-stub",
        &[zen_agent_tui::client::ProviderProfileSnapshot {
            profile_id: "profile-1".to_owned(),
            profile_name: "local-stub".to_owned(),
            provider: "stub".to_owned(),
            provider_family: "stub".to_owned(),
            api_format: "stub".to_owned(),
            api_version: None,
            endpoint_posture: "custom_host".to_owned(),
            auth_source: "none".to_owned(),
            credential_ref: None,
            base_url_host_summary: None,
            default_model: "stub".to_owned(),
            active_model: "stub".to_owned(),
            allowed_model_count: 2,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            max_context_units: 8000,
            auto_compact_threshold: 6000,
            readiness_state: "ready".to_owned(),
            trust_policy_ref: None,
            latest_check: None,
        }],
    );
    assert!(rendered.contains("active_profile"));
    assert!(rendered.contains("local-stub"));
}

#[test]
fn tui_renders_provider_profile_latest_check() {
    let rendered = zen_agent_tui::ui::render_provider_profiles_for_test(
        "anthropic-runtime",
        &[zen_agent_tui::client::ProviderProfileSnapshot {
            profile_id: "profile-1".to_owned(),
            profile_name: "anthropic-runtime".to_owned(),
            provider: "anthropic".to_owned(),
            provider_family: "anthropic".to_owned(),
            api_format: "anthropic_compatible".to_owned(),
            api_version: Some("2023-06-01".to_owned()),
            endpoint_posture: "default_host".to_owned(),
            auth_source: "credential_ref".to_owned(),
            credential_ref: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
            base_url_host_summary: Some("api.anthropic.com".to_owned()),
            default_model: "claude-sonnet-4-5".to_owned(),
            active_model: "claude-sonnet-4-5".to_owned(),
            allowed_model_count: 1,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("provider_runtime.streaming_not_enabled".to_owned()),
            max_context_units: 200_000,
            auto_compact_threshold: 150_000,
            readiness_state: "ready".to_owned(),
            trust_policy_ref: Some("provider.anthropic.default".to_owned()),
            latest_check: Some(zen_agent_tui::client::ProviderCheckEvidenceSnapshot {
                provider: "anthropic".to_owned(),
                provider_family: "anthropic".to_owned(),
                profile_name: "anthropic-runtime".to_owned(),
                profile_id: "profile-1".to_owned(),
                active_model: "claude-sonnet-4-5".to_owned(),
                api_format: "anthropic_compatible".to_owned(),
                api_version: Some("2023-06-01".to_owned()),
                base_url_host_summary: Some("api.anthropic.com".to_owned()),
                transport: "http".to_owned(),
                credential_ref: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
                trust_state: "trusted".to_owned(),
                endpoint_posture: "default_host".to_owned(),
                redaction_marker: "secret_redacted".to_owned(),
                checked_at: "2026-05-28T00:00:00Z".to_owned(),
                status: "ready".to_owned(),
                reason_code: "provider.anthropic.check.ready".to_owned(),
                message: "Provider check succeeded".to_owned(),
            }),
        }],
    );

    assert!(rendered.contains("anthropic"));
    assert!(rendered.contains("provider.anthropic.check.ready"));
    assert!(rendered.contains("secret_redacted"));
    assert!(!rendered.contains("sk-ant"));
}

#[test]
fn tui_renders_external_source_trust_policy_without_secret_values() {
    let rendered = zen_agent_tui::ui::render_external_source_trust_for_test(&[
        zen_agent_tui::client::ExternalSourceTrustPolicySnapshot {
            source_kind: "provider".to_owned(),
            source_id: "provider.default".to_owned(),
            allowed_credential_scopes: vec!["provider".to_owned()],
            allowed_tool_permission_levels: vec!["read".to_owned()],
            allowed_transports: vec!["local".to_owned()],
            allow_network_egress: false,
            allow_local_process: false,
            secret_injection_mode: "env_reference_only".to_owned(),
            diagnostics_visibility: "redacted_summary".to_owned(),
            approval_requirement_override: None,
            redaction_policy_ref: Some("default-redaction".to_owned()),
            readiness_state: "trusted".to_owned(),
        },
    ]);

    assert!(rendered.contains("provider.default"));
    assert!(rendered.contains("trusted"));
    assert!(rendered.contains("env_reference_only"));
    assert!(rendered.contains("redacted_summary"));
    assert!(!rendered.contains("sk-live-secret"));
    assert!(!rendered.contains("secret_value"));
}

#[test]
fn tui_renders_provider_status_with_normalized_capability_metadata() {
    let rendered = zen_agent_tui::ui::render_provider_status_for_test(
        &zen_agent_tui::client::ProviderStatusSnapshot {
            provider: "stub".to_owned(),
            api_format: "stub".to_owned(),
            configured_tool_name_policy: "passthrough".to_owned(),
            effective_tool_name_policy: "passthrough".to_owned(),
            provider_family: "stub".to_owned(),
            api_version: None,
            active_model: "stub-alt".to_owned(),
            base_url: None,
            api_key_env: None,
            timeout_secs: 30,
            streaming: true,
            tool_calls: false,
            max_context_units: Some(4_000),
            unsupported_feature_reason: None,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "unsupported".to_owned(),
            tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
            runtime_implementation: "taiyi".to_owned(),
            active_route_summary: "stub/stub-alt".to_owned(),
            fallback_routes: vec![],
            streaming_mode: "stream".to_owned(),
            catalog_validation_state: "not_enforced".to_owned(),
            rollback_hint: "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy".to_owned(),
            latest_provider_check_status: String::new(),
            latest_provider_check_reason: String::new(),
            latest_provider_fallback_summary: "none".to_owned(),
            latest_provider_error_category: String::new(),
            latest_provider_error_message: String::new(),
        },
    );

    assert!(rendered.contains("tool_calls_state"));
    assert!(rendered.contains("unsupported"));
    assert!(rendered.contains("model_unsupported"));
}

#[tokio::test]
async fn tui_dashboard_reports_runtime_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let rendered = zen_agent_tui::run_dashboard_once_for_test(endpoint.clone(), 220, 80).await?;

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));
    assert!(rendered.contains("zenagent.control.v1"));
    assert!(rendered.contains("SubmitPrompt"));
    assert!(rendered.contains("GetSessionTranscript"));
    assert!(rendered.contains("WatchSessionEvents"));
    assert!(rendered.contains("InterruptSession"));
    assert!(rendered.contains("ResumeSession"));
    assert!(rendered.contains("p5-m5"));
    assert!(rendered.contains("ListExtensions"));
    assert!(rendered.contains("SubmitGatewayPrompt"));
    assert!(rendered.contains("ListCompatibility"));
    assert!(rendered.contains("ListTasks"));
    assert!(rendered.contains("GetTask"));
    assert!(rendered.contains("CancelTask"));
    assert!(rendered.contains("WatchTaskEvents"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_status_uses_service_owned_skill_catalog_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    wait_for_serving(&endpoint).await?;

    let catalog = zen_agent_tui::client::list_skill_catalog(endpoint.clone(), false).await?;
    let entry = catalog
        .entries
        .first()
        .expect("test service should expose at least one skill catalog entry")
        .clone();
    let expected_reason = entry
        .reason_codes
        .first()
        .map(|reason| reason.as_str().to_owned())
        .unwrap_or_else(|| "none".to_owned());

    let rendered = zen_agent_tui::run_dashboard_once_for_test(endpoint.clone(), 220, 80).await?;

    assert!(rendered.contains("Unified Skills"));
    assert!(rendered.contains(&entry.identity.stable_name));
    assert!(rendered.contains(entry.availability.as_str()));
    assert!(rendered.contains(&expected_reason));
    assert!(!rendered.contains("SKILL.md"));
    assert!(!rendered.contains("Bearer "));
    assert!(!rendered.contains("tenant_access_token"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
#[test]
fn tui_formats_channel_delivery_worker_status() {
    let rendered = zen_agent_tui::ui::format_channel_delivery_worker_status_summary(
        &zen_agent_tui::client::ChannelDeliveryWorkerStatusSnapshot {
            enabled: true,
            lease_name: "channel_delivery_worker".to_owned(),
            lease_acquired: true,
            holder_summary: "holder:***1234".to_owned(),
            held_by_current_process: true,
            heartbeat_at: "2026-07-07T00:00:00Z".to_owned(),
            expires_at: "2026-07-07T00:00:10Z".to_owned(),
            last_tick_started_at: "2026-07-07T00:00:01Z".to_owned(),
            last_tick_finished_at: "2026-07-07T00:00:02Z".to_owned(),
            last_tick_result_summary: "processed=1 sent=1 retry_scheduled=0 degraded=0 failed=0"
                .to_owned(),
            contention_state: "held_by_current_process".to_owned(),
            backoff_reason: String::new(),
        },
    );

    assert!(rendered.contains("channel_delivery_worker"));
    assert!(rendered.contains("holder:***1234"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("raw_response"));
}

#[tokio::test]
async fn tui_channel_review_view_renders_service_owned_diagnostics() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let mut channels =
        zen_agent_proto::control::channel_control_client::ChannelControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    channels
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "email.default".to_owned(),
            enabled: true,
        })
        .await?;
    channels
        .submit_channel_ingress(zen_agent_proto::control::SubmitChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "tui-review-msg-1".to_owned(),
            external_thread_id: "subject:tui-review".to_owned(),
            external_user_id: "sender@example.com".to_owned(),
            text: "needs tui review".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?;

    let rendered = zen_agent_tui::run_channel_review_once_for_test(
        endpoint.clone(),
        Some("email.default".to_owned()),
    )
    .await?;

    assert!(rendered.contains("tui-review-msg-1"));
    assert!(rendered.contains("sender@example.com"));
    assert!(rendered.contains("REVIEW_NEEDED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_disconnect_does_not_stop_service() -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let _ = zen_agent_tui::run_dashboard_once_for_test(endpoint.clone(), 72, 16).await?;

    let mut client = HealthControlClient::connect(endpoint.clone()).await?;
    let reply = client.check(HealthCheckRequest {}).await?.into_inner();
    assert_eq!(reply.status, "SERVING");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_transcript_screen_renders_backend_owned_messages() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = seed_single_turn(endpoint.clone()).await?;

    let rendered =
        zen_agent_tui::run_transcript_once_for_test(endpoint.clone(), session_id, 72, 16).await?;

    assert!(rendered.contains("hello world"));
    assert!(rendered.contains("stub-echo: hello world"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn reconnecting_tui_session_panel_reads_interrupted_state_from_backend() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    interrupt_session(endpoint.clone(), session_id.clone()).await?;

    let rendered =
        zen_agent_tui::run_session_once_for_test(endpoint.clone(), session_id, 72, 16).await?;

    assert!(rendered.contains("INTERRUPTED"));
    assert!(rendered.contains("SessionInterrupted"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_task_board_renders_multi_task_states() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let first = start_session(endpoint.clone()).await?;
    let second = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), first, "background:echo queued work").await?;
    submit_prompt(endpoint.clone(), second, "approval:deploy prod").await?;

    let rendered = zen_agent_tui::run_tasks_once_for_test(endpoint.clone(), 120, 24).await?;

    assert!(rendered.contains("WAITING_APPROVAL"));
    assert!(rendered.contains("PLANNED") || rendered.contains("COMPLETED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn reconnecting_tui_task_board_reads_background_completion_from_backend() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id, "background:echo hello world").await?;

    let mut rendered = String::new();
    for _ in 0..20 {
        rendered = zen_agent_tui::run_tasks_once_for_test(endpoint.clone(), 240, 24).await?;
        if rendered.contains("COMPLETED") && rendered.contains("SUCCEEDED") {
            break;
        }
        sleep(Duration::from_millis(150)).await;
    }

    assert!(rendered.contains("COMPLETED"));
    assert!(rendered.contains("SUCCEEDED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_session_view_renders_diagnostics_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let rendered =
        zen_agent_tui::run_session_diagnostics_once_for_test(endpoint.clone(), session_id, 120, 30)
            .await?;

    assert!(rendered.contains("ToolCallCompleted"));
    assert!(rendered.contains("tool_budget"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_task_view_renders_diagnostics_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let task_id = submit_prompt_and_return_task(
        endpoint.clone(),
        session_id,
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let rendered =
        zen_agent_tui::run_task_diagnostics_once_for_test(endpoint.clone(), task_id, 120, 30)
            .await?;

    assert!(rendered.contains("native.echo"));
    assert!(rendered.contains("TaskTransitioned"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_chat_view_renders_live_session_workflow() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id.clone(), "hello tui chat").await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.fs.write {\"path\":\"tui.txt\",\"content\":\"ok\"}",
    )
    .await?;

    let rendered =
        zen_agent_tui::run_chat_once_for_test(endpoint.clone(), session_id, 120, 30).await?;

    assert!(rendered.contains("Chat"));
    assert!(rendered.contains("hello tui chat"));
    assert!(rendered.contains("stub-echo: hello tui chat"));
    assert!(rendered.contains("PENDING"));
    assert!(rendered.contains("approval"));
    assert!(rendered.contains("Composer"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_reconnect_after_resume_renders_pending_approval_from_backend_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    submit_prompt(endpoint.clone(), session_id.clone(), "approval:deploy prod").await?;
    interrupt_session(endpoint.clone(), session_id.clone()).await?;
    zen_agent_tui::client::resume_session(endpoint.clone(), session_id.clone()).await?;

    let rendered =
        zen_agent_tui::run_chat_once_for_test(endpoint.clone(), session_id, 120, 30).await?;

    assert!(rendered.contains("WAITING_APPROVAL"));
    assert!(rendered.contains("PENDING"));
    assert!(rendered.contains("ApprovalRequired"));
    assert!(rendered.contains("SessionResumed") || rendered.contains("IDLE"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_client_can_submit_watch_and_approve_without_runtime_ownership() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let before =
        zen_agent_tui::client::fetch_session_snapshot(endpoint.clone(), session_id.clone()).await?;
    let reply = zen_agent_tui::client::submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "hello tui client".to_owned(),
        vec![],
    )
    .await?;
    let events = zen_agent_tui::client::watch_chat_runtime_events(
        endpoint.clone(),
        session_id,
        before.runtime_event_count,
        64,
        8,
    )
    .await?;

    assert_eq!(reply.assistant_text, "stub-echo: hello tui client");
    assert!(events
        .iter()
        .any(|event| event.event_type == "AssistantDelta"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_interactive_chat_script_submits_prompt_and_streams_reply() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let rendered = zen_agent_tui::run_interactive_chat_script_for_test(
        endpoint.clone(),
        session_id,
        vec![
            zen_agent_tui::InteractiveChatTestAction::Type("hello tui interactive".to_owned()),
            zen_agent_tui::InteractiveChatTestAction::Submit,
            zen_agent_tui::InteractiveChatTestAction::WaitForEvent(
                "AssistantTurnCompleted".to_owned(),
            ),
        ],
        120,
        32,
    )
    .await?;

    assert!(rendered.contains("user: hello tui interactive"));
    assert!(rendered.contains("assistant: stub-echo: hello tui interactive"));
    assert!(rendered.contains("AssistantTurnCompleted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_interactive_chat_script_handles_approval_interrupt_resume_and_cancel() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let rendered = zen_agent_tui::run_interactive_chat_script_for_test(
        endpoint.clone(),
        session_id.clone(),
        vec![
            zen_agent_tui::InteractiveChatTestAction::Type(
                "tool:native.fs.write {\"path\":\"m2.txt\",\"content\":\"ok\"}".to_owned(),
            ),
            zen_agent_tui::InteractiveChatTestAction::Submit,
            zen_agent_tui::InteractiveChatTestAction::WaitForEvent("ApprovalRequired".to_owned()),
            zen_agent_tui::InteractiveChatTestAction::Approve(
                "approved from tui script".to_owned(),
            ),
            zen_agent_tui::InteractiveChatTestAction::Interrupt,
            zen_agent_tui::InteractiveChatTestAction::Resume,
        ],
        120,
        32,
    )
    .await?;

    assert!(rendered.contains("ApprovalRequired") || rendered.contains("APPROVED"));
    assert!(rendered.contains("APPROVED"));
    assert!(rendered.contains("SessionResumed") || rendered.contains("IDLE"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn dashboard_can_boot_from_profile_config_without_explicit_endpoint() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;

    let rendered = zen_agent_tui::run_dashboard_once_with_profile_for_test(
        None,
        Some(layout.profile_dir.clone()),
        120,
        24,
    )
    .await?;

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn tui_client_remains_thin_control_plane_client() {
    let source = include_str!("../src/client.rs");
    assert!(!source.contains("sqlx"));
    assert!(!source.contains("Sqlite"));
    assert!(!source.contains("OpenAiCompatibleChatModel"));
}

#[test]
fn tui_renders_channel_transport_pilot_status() {
    let rendered = zen_agent_tui::ui::render_channel_transport_pilot_for_test(
        &zen_agent_tui::client::ChannelTransportPilotSnapshot {
            adapter_id: "email.default".to_owned(),
            status: "PILOT_READY".to_owned(),
            details: "fixture-backed Email transport pilot".to_owned(),
            next_cursor: "fixture-mail-2".to_owned(),
            polled_messages: 1,
            accepted_messages: 0,
            review_needed: 1,
            duplicate_messages: 0,
            degraded_reason: String::new(),
        },
        100,
        20,
    );

    assert!(rendered.contains("email.default"));
    assert!(rendered.contains("PILOT_READY"));
    assert!(rendered.contains("review_needed=1"));
}

#[test]
fn tui_renders_channel_source_evidence_in_task_diagnostics() {
    let rendered = zen_agent_tui::ui::render_channel_prompt_evidence_for_test(
        &zen_agent_tui::client::ChannelPromptEvidenceSnapshot {
            task_id: "task-1".to_owned(),
            adapter_id: "email.default".to_owned(),
            channel_kind: "EMAIL".to_owned(),
            risk_class: "USER_EXTERNAL".to_owned(),
            external_message_id: "tui-m2-msg".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            identity_binding_id: "identity-1".to_owned(),
            thread_binding_id: "thread-1".to_owned(),
            binding_state: "ACTIVE".to_owned(),
            attachment_skipped_reason: String::new(),
            ingress_diagnostic_id: "diag-1".to_owned(),
            source_ingress_event_id: "ingress-1".to_owned(),
            delivery_target: "email.default:email:subject:v0.5.2-pilot".to_owned(),
        },
        100,
        20,
    );

    assert!(rendered.contains("email.default"));
    assert!(rendered.contains("tui-m2-msg"));
    assert!(rendered.contains("subject:v0.5.2-pilot"));
    assert!(rendered.contains("email.default:email:subject:v0.5.2-pilot"));
}

#[test]
fn tui_renders_draft_followup_status_panel() {
    let draft = zen_agent_tui::client::DraftFollowUpResumeSnapshot {
        follow_up_task_id: "follow-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        source_session_id: "session-1".to_owned(),
        draft_task_id: "task-1".to_owned(),
        status: "DRAFT_CREATED".to_owned(),
        autonomy_decision_kind: "DRAFT_ONLY".to_owned(),
        blocked_reason: String::new(),
        delegation_scope_id: String::new(),
        channel_adapter_id: "email.default".to_owned(),
        external_thread_id: "subject:v0.5.2-pilot".to_owned(),
        source_channel_message_id: "mail-1".to_owned(),
        trigger_evidence: "CHANNEL_MESSAGE mail-1".to_owned(),
    };
    let rendered = zen_agent_tui::ui::render_draft_follow_up_resume_for_test(&draft, 120, 20);
    assert!(rendered.contains("DRAFT_CREATED"));
    assert!(rendered.contains("task-1"));
    assert!(rendered.contains("email.default"));
}

#[test]
fn tui_renders_aggregated_diagnostics_panel() {
    let snapshot = zen_agent_tui::client::AggregatedDiagnosticsSnapshot {
        scope_kind: "GOAL".to_owned(),
        session_id: None,
        goal_id: Some("goal-1".to_owned()),
        channel_adapter_id: None,
        active_goal_id: Some("goal-1".to_owned()),
        latest_task_id: Some("task-1".to_owned()),
        latest_channel_adapter_id: Some("email.default".to_owned()),
        latest_channel_thread_id: Some("subject:v0.5.2-pilot".to_owned()),
        latest_channel_message_id: Some("mail-1".to_owned()),
        latest_channel_delivery_state: Some("PENDING".to_owned()),
        latest_autonomy_decision_kind: Some("DRAFT_ONLY".to_owned()),
        latest_draft_status: Some("DRAFT_CREATED".to_owned()),
        latest_draft_task_id: Some("task-draft".to_owned()),
        follow_up_count: 1,
        ready_follow_up_count: 1,
        watch_trigger_count: 1,
        goal_memory_link_count: 3,
        memory_evidence_chunk_count: 1,
        memory_evidence_pending_review_count: 0,
        latest_memory_evidence_chunk_id: Some("mev:chunk".to_owned()),
        latest_memory_evidence_source_kind: Some("TOOL_OUTPUT_PROJECTION".to_owned()),
        latest_memory_evidence_lifecycle_state: Some("ADMITTED".to_owned()),
        memory_evidence_degraded_reason: None,
        learning_intent_count: 1,
        pending_learning_intent_count: 1,
        latest_learning_intent_kind: Some("PROFILE_FACT_UPDATE".to_owned()),
        latest_learning_intent_state: Some("PENDING_REVIEW".to_owned()),
        latest_learning_route_target: None,
        learning_degraded_reason: None,
        latest_prompt_guard_verdict: Some("ALLOW".to_owned()),
        latest_prompt_guard_reason_code: Some("clean".to_owned()),
        latest_tool_compaction_rule_id: Some("json_field_prune".to_owned()),
        latest_tool_compaction_original_bytes: Some(128),
        latest_tool_compaction_compacted_bytes: Some(64),
        latest_tool_compaction_reason: None,
        tool_compaction_degraded_reason: None,
        tool_registered_count: 8,
        tool_visible_count: 8,
        tool_conflict_count: 0,
        toolsets: vec!["core".to_owned(), "filesystem".to_owned()],
        schedule_intent_count: 1,
        pending_schedule_intent_count: 1,
        latest_schedule_intent_id: Some("schedule-1".to_owned()),
        latest_schedule_intent_state: Some("PENDING_REVIEW".to_owned()),
        latest_schedule_next_due_at: Some("2026-05-18T09:00:00Z".to_owned()),
        schedule_intent_degraded_reason: None,
        recurring_trigger_count: 1,
        due_recurring_trigger_count: 0,
        latest_recurring_trigger_id: Some("trigger-1".to_owned()),
        latest_recurring_next_due_at: Some("2026-05-18T09:00:00Z".to_owned()),
        latest_recurring_last_fired_at: None,
        latest_scheduler_gate_policy: Some("NORMAL".to_owned()),
        latest_scheduler_gate_reason: None,
        recurring_trigger_degraded_reason: None,
        scheduled_automation_run_count: 1,
        latest_scheduled_automation_run_id: Some("run-1".to_owned()),
        latest_scheduled_automation_state: Some("OBSERVED".to_owned()),
        latest_scheduled_automation_kind: Some("OBSERVE_ONLY".to_owned()),
        latest_scheduled_automation_autonomy_decision_kind: Some("OBSERVE_ONLY".to_owned()),
        latest_scheduled_automation_delivery_attempt_id: None,
        latest_scheduled_automation_tool_call_id: None,
        latest_scheduled_automation_approval_request_id: None,
        scheduled_automation_degraded_reason: None,
        degraded_sections: vec![],
        goal_memory_links: vec![],
    };

    let rendered = zen_agent_tui::ui::render_aggregated_diagnostics_for_test(&snapshot, 120, 30);

    assert!(rendered.contains("GOAL"));
    assert!(rendered.contains("goal-1"));
    assert!(rendered.contains("DRAFT_CREATED"));
    assert!(rendered.contains("email.default"));
    assert!(rendered.contains("memory_evidence"));
    assert!(rendered.contains("learning_intents"));
    assert!(rendered.contains("prompt_guard"));
    assert!(rendered.contains("tool_compaction"));
    assert!(rendered.contains("tools: registered=8"));
    assert!(rendered.contains("schedule_intents: 1"));
    assert!(rendered.contains("schedule-1"));
    assert!(rendered.contains("recurring_triggers: 1"));
    assert!(rendered.contains("trigger-1"));
    assert!(rendered.contains("scheduled_automation: 1"));
    assert!(rendered.contains("gate"));
    assert!(rendered.contains("run-1"));
    assert!(rendered.contains("OBSERVED"));
}

#[tokio::test]
async fn tui_fetches_and_renders_memory_evidence_panel() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "use a tool to echo hello",
    )
    .await?;

    let mut session_client =
        zen_agent_proto::control::session_control_client::SessionControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let session = session_client
        .get_session(zen_agent_proto::control::GetSessionRequest {
            session_id: session_id.clone(),
        })
        .await?
        .into_inner();

    let rendered = zen_agent_tui::run_memory_evidence_once_for_test(
        endpoint.clone(),
        session.workspace_id,
        None,
        Some(session_id),
        "SESSION".to_owned(),
        120,
        16,
    )
    .await?;

    assert!(rendered.contains("Memory Evidence"));
    assert!(rendered.contains("TOOL_OUTPUT_PROJECTION"));
    assert!(rendered.contains("ADMITTED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_interactive_chat_smoke() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let rendered = zen_agent_tui::run_interactive_chat_script_for_test(
        endpoint.clone(),
        session_id,
        vec![
            zen_agent_tui::InteractiveChatTestAction::Type("hello alias tui".to_owned()),
            zen_agent_tui::InteractiveChatTestAction::Submit,
            zen_agent_tui::InteractiveChatTestAction::WaitForEvent(
                "AssistantTurnCompleted".to_owned(),
            ),
        ],
        120,
        32,
    )
    .await?;

    assert!(rendered.contains("assistant: stub-echo: hello alias tui"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_streaming_render_smoke() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id.clone(), "hello render smoke").await?;

    let rendered =
        zen_agent_tui::run_chat_once_for_test(endpoint.clone(), session_id, 120, 30).await?;

    assert!(rendered.contains("hello render smoke"));
    assert!(rendered.contains("stub-echo: hello render smoke"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn start_session(endpoint: String) -> Result<String> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, StartSessionRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    Ok(started.session_id)
}

async fn submit_prompt(endpoint: String, session_id: String, prompt_text: &str) -> Result<()> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, SubmitPromptRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    client
        .submit_prompt(SubmitPromptRequest {
            session_id,
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;
    Ok(())
}

async fn interrupt_session(endpoint: String, session_id: String) -> Result<()> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, InterruptSessionRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    client
        .interrupt_session(InterruptSessionRequest { session_id })
        .await?;
    Ok(())
}

async fn seed_single_turn(endpoint: String) -> Result<String> {
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint, session_id.clone(), "hello world").await?;
    Ok(session_id)
}

async fn submit_prompt_and_return_task(
    endpoint: String,
    session_id: String,
    prompt_text: &str,
) -> Result<String> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, SubmitPromptRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    let reply = client
        .submit_prompt(SubmitPromptRequest {
            session_id,
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();
    Ok(reply.task_id)
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    spawn_test_server_with_database(&temp_sqlite_database_url("tui-smoke")).await
}

async fn spawn_test_server_with_database(
    database_url: &str,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let endpoint = format!("http://{}", addr);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let database_url = database_url.to_owned();
    let workspace_root = temp_workspace_root("tui-smoke-workspace")?;

    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown_database_url_workspace_root(
            listener,
            database_url,
            workspace_root,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });

    Ok((endpoint, shutdown_tx, server_task))
}

async fn wait_for_serving(endpoint: &str) -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    for _ in 0..40 {
        if let Ok(mut client) = HealthControlClient::connect(endpoint.to_owned()).await {
            if let Ok(reply) = client.check(HealthCheckRequest {}).await {
                if reply.into_inner().status == "SERVING" {
                    return Ok(());
                }
            }
        }
        sleep(Duration::from_millis(50)).await;
    }

    anyhow::bail!("service never reached SERVING")
}

async fn spawn_profile_service(
    profile_dir: &std::path::Path,
) -> Result<(oneshot::Sender<()>, tokio::task::JoinHandle<Result<()>>)> {
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(profile_dir.to_path_buf()),
    )?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::spawn(async move {
        let listener = TcpListener::bind(config.bind_address).await?;
        zen_agent_service::run_with_listener_shutdown_and_database_url(
            listener,
            config.database_url,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });
    Ok((shutdown_tx, server_task))
}

async fn reserve_local_addr() -> Result<std::net::SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    Ok(listener.local_addr()?)
}

fn write_profile_endpoints(
    layout: &zen_agent_core::LocalProfileLayout,
    addr: std::net::SocketAddr,
) -> Result<()> {
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"{addr}",
  "database_url":"{}",
  "chat_model": {{
    "provider":"stub",
    "base_url":null,
    "model":null,
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30
  }}
}}"#,
            layout.database_url()
        ),
    )?;
    std::fs::write(
        &layout.client_config_path,
        format!(r#"{{"service_endpoint":"http://{addr}"}}"#),
    )?;
    Ok(())
}

fn session_snapshot(
    session_id: &str,
    lifecycle_state: &str,
    last_event_type: &str,
) -> zen_agent_tui::client::SessionSnapshot {
    zen_agent_tui::client::SessionSnapshot {
        session_id: session_id.to_owned(),
        lifecycle_state: lifecycle_state.to_owned(),
        workspace_id: "workspace-1".to_owned(),
        runtime_event_count: 1,
        last_event_type: last_event_type.to_owned(),
        authorization_root: "E:/taiyi-soft/zen-agent".into(),
        working_directory: "E:/taiyi-soft/zen-agent".into(),
    }
}

fn transcript_snapshot(
    session_id: &str,
    items: Vec<(&str, &str)>,
) -> zen_agent_tui::client::SessionTranscriptSnapshot {
    zen_agent_tui::client::SessionTranscriptSnapshot {
        session_id: session_id.to_owned(),
        items: items
            .into_iter()
            .enumerate()
            .map(
                |(index, (role, text))| zen_agent_tui::client::TranscriptItemSnapshot {
                    sequence_no: index as u64 + 1,
                    role: role.to_owned(),
                    text: text.to_owned(),
                    source_event_type: "TranscriptProjected".to_owned(),
                    recorded_at: "2026-05-06T00:00:00Z".to_owned(),
                },
            )
            .collect(),
        runtime_event_count: 2,
        last_event_type: "AssistantTurnCompleted".to_owned(),
    }
}

fn task_snapshot(task_id: &str, lifecycle_state: &str) -> zen_agent_tui::client::TaskSnapshot {
    zen_agent_tui::client::TaskSnapshot {
        task_id: task_id.to_owned(),
        session_id: "session-1".to_owned(),
        lifecycle_state: lifecycle_state.to_owned(),
        workspace_id: "workspace-1".to_owned(),
        input_text: "tool:native.fs.write".to_owned(),
        task_event_count: 0,
        last_event_type: "TaskTransitioned".to_owned(),
        latest_approval_request_id: String::new(),
        latest_approval_request_state: "PENDING".to_owned(),
        latest_background_job_id: String::new(),
        latest_background_job_state: String::new(),
    }
}

fn approval_snapshot(
    approval_request_id: &str,
    approval_state: &str,
) -> zen_agent_tui::client::ApprovalRequestSnapshot {
    zen_agent_tui::client::ApprovalRequestSnapshot {
        approval_request_id: approval_request_id.to_owned(),
        task_id: "task-1".to_owned(),
        approval_state: approval_state.to_owned(),
        requested_action: "native.fs.write".to_owned(),
        reason: "workspace write requires approval".to_owned(),
        resolution_note: String::new(),
        command: None,
        path: Some("tui.txt".to_owned()),
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        authorization_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        working_directory: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_WRITE".to_owned(),
        estimated_tool_units: 1,
        risk_reason: "workspace write mutates repository state".to_owned(),
        pattern_key: "profile:local|tool:native.fs.write|sandbox:WORKSPACE_WRITE|path:tui.txt"
            .to_owned(),
        operator_explanation: "Writes a file inside the configured workspace.".to_owned(),
        remembered_decision_state: "NONE".to_owned(),
    }
}

fn denied_approval_snapshot(
    approval_request_id: &str,
    resolution_note: &str,
) -> zen_agent_tui::client::ApprovalRequestSnapshot {
    zen_agent_tui::client::ApprovalRequestSnapshot {
        approval_request_id: approval_request_id.to_owned(),
        task_id: "task-1".to_owned(),
        approval_state: "DENIED".to_owned(),
        requested_action: "deploy prod".to_owned(),
        reason: "approval required for prompt".to_owned(),
        resolution_note: resolution_note.to_owned(),
        command: Some("deploy prod".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        authorization_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        working_directory: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "shell command can mutate deployment target".to_owned(),
        pattern_key:
            "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:deploy prod"
                .to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
        remembered_decision_state: "NONE".to_owned(),
    }
}

fn budget_snapshot(session_id: &str) -> zen_agent_tui::client::BudgetUsageSnapshot {
    zen_agent_tui::client::BudgetUsageSnapshot {
        session_id: session_id.to_owned(),
        consumed_tool_units: 1,
        max_tool_units: 12,
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn temp_workspace_root(name: &str) -> Result<PathBuf> {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
