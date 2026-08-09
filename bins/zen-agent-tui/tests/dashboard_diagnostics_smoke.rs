use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use zen_agent_tui::dashboard::{DashboardState, DashboardTab, DashboardTabPanel, TabAction};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent {
        code,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn aggregated_snapshot() -> zen_agent_tui::client::AggregatedDiagnosticsSnapshot {
    zen_agent_tui::client::AggregatedDiagnosticsSnapshot {
        scope_kind: "session".to_owned(),
        session_id: Some("session-m5".to_owned()),
        goal_id: Some("goal-m5".to_owned()),
        channel_adapter_id: Some("feishu.default".to_owned()),
        active_goal_id: Some("goal-m5".to_owned()),
        latest_task_id: Some("task-m5".to_owned()),
        latest_channel_adapter_id: Some("feishu.default".to_owned()),
        latest_channel_thread_id: Some("thread-m5".to_owned()),
        latest_channel_message_id: Some("msg-m5".to_owned()),
        latest_channel_delivery_state: Some("DELIVERED".to_owned()),
        latest_autonomy_decision_kind: Some("ASK_BEFORE_ACTION".to_owned()),
        latest_draft_status: Some("READY".to_owned()),
        latest_draft_task_id: Some("draft-task-m5".to_owned()),
        follow_up_count: 3,
        ready_follow_up_count: 1,
        watch_trigger_count: 2,
        goal_memory_link_count: 1,
        memory_evidence_chunk_count: 5,
        memory_evidence_pending_review_count: 2,
        latest_memory_evidence_chunk_id: Some("chunk-m5".to_owned()),
        latest_memory_evidence_source_kind: Some("SESSION".to_owned()),
        latest_memory_evidence_lifecycle_state: Some("PENDING_REVIEW".to_owned()),
        memory_evidence_degraded_reason: None,
        learning_intent_count: 4,
        pending_learning_intent_count: 1,
        latest_learning_intent_kind: Some("PROFILE_FACT_UPDATE".to_owned()),
        latest_learning_intent_state: Some("NEEDS_REVIEW".to_owned()),
        latest_learning_route_target: Some("profile".to_owned()),
        learning_degraded_reason: None,
        latest_prompt_guard_verdict: Some("ALLOW".to_owned()),
        latest_prompt_guard_reason_code: Some("ok".to_owned()),
        latest_tool_compaction_rule_id: Some("rule-m5".to_owned()),
        latest_tool_compaction_original_bytes: Some(2048),
        latest_tool_compaction_compacted_bytes: Some(512),
        latest_tool_compaction_reason: Some("threshold".to_owned()),
        tool_compaction_degraded_reason: None,
        tool_registered_count: 12,
        tool_visible_count: 10,
        tool_conflict_count: 0,
        toolsets: vec!["core".to_owned(), "mcp".to_owned()],
        schedule_intent_count: 2,
        pending_schedule_intent_count: 1,
        latest_schedule_intent_id: Some("schedule-m5".to_owned()),
        latest_schedule_intent_state: Some("PENDING".to_owned()),
        latest_schedule_next_due_at: Some("2026-07-09T08:00:00Z".to_owned()),
        schedule_intent_degraded_reason: None,
        recurring_trigger_count: 2,
        due_recurring_trigger_count: 1,
        latest_recurring_trigger_id: Some("trigger-m5".to_owned()),
        latest_recurring_next_due_at: Some("2026-07-09T09:00:00Z".to_owned()),
        latest_recurring_last_fired_at: Some("2026-07-09T07:00:00Z".to_owned()),
        latest_scheduler_gate_policy: Some("operator_gate".to_owned()),
        latest_scheduler_gate_reason: Some("approval_required".to_owned()),
        recurring_trigger_degraded_reason: None,
        scheduled_automation_run_count: 1,
        latest_scheduled_automation_run_id: Some("run-m5".to_owned()),
        latest_scheduled_automation_state: Some("WAITING_APPROVAL".to_owned()),
        latest_scheduled_automation_kind: Some("FOLLOW_UP".to_owned()),
        latest_scheduled_automation_autonomy_decision_kind: Some("ASK_BEFORE_ACTION".to_owned()),
        latest_scheduled_automation_delivery_attempt_id: Some("delivery-m5".to_owned()),
        latest_scheduled_automation_tool_call_id: Some("tool-call-m5".to_owned()),
        latest_scheduled_automation_approval_request_id: Some("approval-m5".to_owned()),
        scheduled_automation_degraded_reason: None,
        degraded_sections: vec!["learning".to_owned()],
        goal_memory_links: vec![zen_agent_tui::client::GoalMemoryLinkSnapshot {
            goal_memory_link_id: "goal-memory-link-m5".to_owned(),
            goal_id: "goal-m5".to_owned(),
            kind: "session".to_owned(),
            source_id: "session-m5".to_owned(),
            source_description: "latest session context".to_owned(),
        }],
    }
}

#[test]
fn diagnostics_tab_renders_aggregated_snapshot_and_filters() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Diagnostics,
        Some("session-m5".to_owned()),
    );
    let mut tab = zen_agent_tui::dashboard::diagnostics_tab::DiagnosticsTab::new(
        Some("session-m5".to_owned()),
        Some("goal-m5".to_owned()),
        Some("feishu.default".to_owned()),
        20,
    );

    tab.set_snapshot(aggregated_snapshot());
    let rendered = tab.draw_lines(&state).join("\n");

    assert!(rendered.contains("Diagnostics"));
    assert!(rendered.contains("session=session-m5"));
    assert!(rendered.contains("goal=goal-m5"));
    assert!(rendered.contains("channel=feishu.default"));
    assert!(rendered.contains("latest_task_id: task-m5"));
    assert!(rendered.contains("follow_up_count: 3"));
    assert!(rendered.contains("ready_follow_up_count: 1"));
    assert!(rendered.contains("memory_evidence_chunk_count: 5"));
    assert!(rendered.contains("tool_registered_count: 12"));
    assert!(rendered.contains("tool_visible_count: 10"));
    assert!(rendered.contains("degraded_sections: learning"));
    assert!(rendered.contains("Memory Evidence: use --view memory-evidence --once"));
}

#[test]
fn diagnostics_tab_refresh_key_queues_read_only_refresh() {
    let mut tab =
        zen_agent_tui::dashboard::diagnostics_tab::DiagnosticsTab::new(None, None, None, 20);
    assert!(tab.refresh_requested());

    tab.mark_refresh_attempted();
    assert!(!tab.refresh_requested());

    assert_eq!(
        tab.handle_key(key(KeyCode::Char('r'))),
        TabAction::Status("Diagnostics refresh requested".to_owned())
    );
    assert!(tab.refresh_requested());

    assert_eq!(
        tab.take_pending_intent(),
        Some(zen_agent_tui::dashboard::diagnostics_tab::DiagnosticsIntent::Refresh)
    );
}

#[test]
fn diagnostics_tab_redacts_sensitive_text_from_rendered_lines() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051?tenant_access_token=top-secret".to_owned(),
        DashboardTab::Diagnostics,
        Some("session app_secret=hidden Bearer live-token".to_owned()),
    );
    let mut snapshot = aggregated_snapshot();
    snapshot.latest_channel_message_id = Some("Bearer message-token".to_owned());
    let mut tab = zen_agent_tui::dashboard::diagnostics_tab::DiagnosticsTab::new(
        Some("session app_secret=hidden".to_owned()),
        None,
        None,
        20,
    );
    tab.set_snapshot(snapshot);

    let rendered = tab.draw_lines(&state).join("\n");
    assert!(rendered.contains("REDACTED"));
    assert!(!rendered.contains("top-secret"));
    assert!(!rendered.contains("hidden"));
    assert!(!rendered.contains("live-token"));
    assert!(!rendered.contains("message-token"));
    assert!(!rendered.contains("Bearer "));
}

#[test]
fn operator_m5_mounts_real_diagnostics_panel() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Diagnostics,
        Some("session-m5".to_owned()),
    );
    let mut panels = zen_agent_tui::dashboard::DashboardPanels::operator_m5(
        Some("session-m5".to_owned()),
        Vec::new(),
    );

    assert!(panels.set_diagnostics_snapshot(aggregated_snapshot()));
    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 36);

    assert!(rendered.contains("F6 Diagnostics"));
    assert!(rendered.contains("Diagnostics"));
    assert!(rendered.contains("latest_task_id: task-m5"));
    assert!(!rendered.contains("Diagnostics panel will be implemented in V0.12.1-M5"));
}

#[test]
fn run_dashboard_uses_operator_m5_registry() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/dashboard/mod.rs"),
    )
    .expect("dashboard mod");

    assert!(source.contains("pub fn operator_m5("));
    assert!(source.contains("DashboardPanels::operator_m5(session_id.clone(), skill_names)"));
    assert!(!source.contains("let mut panels = DashboardPanels::operator_m4(session_id.clone())"));
}

#[test]
fn dashboard_diagnostics_does_not_claim_memory_evidence_tab() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Diagnostics,
        None,
    );
    let mut panels = zen_agent_tui::dashboard::DashboardPanels::operator_m5(None, Vec::new());
    panels.set_diagnostics_snapshot(aggregated_snapshot());

    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 36);

    assert!(rendered.contains("Memory Evidence: use --view memory-evidence --once"));
    assert!(!rendered.contains("Memory Evidence Tab"));
}
