use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use std::fs;
use std::path::Path;
use zen_agent_tui::dashboard::chat_tab::{render_chat_tab_lines, ChatIntent, ChatTab};
use zen_agent_tui::dashboard::DashboardTabPanel;
use zen_agent_tui::ui::InteractiveChatState;

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|err| panic!("failed to read {path}: {err}"))
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

#[test]
fn cli_initial_skills_render_in_chat_header() {
    let state = InteractiveChatState::for_session_with_skills(
        "session-1".to_owned(),
        vec!["skill.safe-execution".to_owned()],
    );

    let rendered = render_chat_tab_lines(Some(&state), Some("session-1"), true, None).join("\n");

    assert!(rendered.contains("skills: skill.safe-execution"));
}

#[test]
fn chat_tab_preserves_initial_skills_across_snapshot_bootstrap() {
    use zen_agent_tui::dashboard::chat_tab::ChatTab;
    use zen_agent_tui::dashboard::DashboardTabPanel;

    let mut panel = ChatTab::new_with_skills(
        Some("session-1".to_owned()),
        vec!["skill.safe-execution".to_owned()],
    );
    assert!(panel.state().is_none(), "ChatTab starts unloaded");
    panel.on_focus();
    assert_eq!(
        panel.state().unwrap().active_skills.to_vec(),
        vec!["skill.safe-execution".to_owned()]
    );

    let mut unloaded = ChatTab::new_with_skills(
        Some("session-1".to_owned()),
        vec!["skill.codegen".to_owned()],
    );
    assert!(unloaded.state().is_none());
    unloaded.apply_snapshot(&minimal_chat_workflow_snapshot("session-1"));
    assert_eq!(
        unloaded.state().unwrap().active_skills.to_vec(),
        vec!["skill.codegen".to_owned()]
    );
}

fn minimal_chat_workflow_snapshot(session_id: &str) -> zen_agent_tui::client::ChatWorkflowSnapshot {
    zen_agent_tui::client::ChatWorkflowSnapshot {
        session: zen_agent_tui::client::SessionSnapshot {
            session_id: session_id.to_owned(),
            lifecycle_state: "IDLE".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            runtime_event_count: 0,
            last_event_type: "AssistantTurnCompleted".to_owned(),
            authorization_root: "E:/workspace".into(),
            working_directory: "E:/workspace".into(),
        },
        transcript: zen_agent_tui::client::SessionTranscriptSnapshot {
            session_id: session_id.to_owned(),
            items: Vec::new(),
            runtime_event_count: 0,
            last_event_type: "AssistantTurnCompleted".to_owned(),
        },
        latest_task: None,
        latest_approval: None,
        budget_usage: zen_agent_tui::client::BudgetUsageSnapshot {
            session_id: session_id.to_owned(),
            consumed_tool_units: 0,
            max_tool_units: 12,
        },
        runtime_events: Vec::new(),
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
    }
}

#[test]
fn tui_main_exposes_repeated_skill_flag() {
    let source = read("src/main.rs");

    assert!(source.contains("skill_names: Vec<String>"));
    assert!(source.contains("#[arg(long = \"skill\")]"));
    assert!(source.contains("cli.skill_names"));
}

#[test]
fn chat_tab_submit_intent_carries_active_skills() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session_with_skills(
        "session-1".to_owned(),
        vec!["skill.safe-execution".to_owned()],
    ));
    panel
        .state_mut_for_test()
        .composer
        .insert_str("ship the patch");

    let _ = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::SubmitPrompt {
            prompt_text: "ship the patch".to_owned(),
            skill_names: vec!["skill.safe-execution".to_owned()],
        })
    );
}

#[test]
fn composer_skill_directive_emits_typed_attach_without_local_mutation() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session("session-1".to_owned()));
    panel
        .state_mut_for_test()
        .composer
        .insert_str("/skill skill.safe-execution");

    let action = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::AttachDirect {
            skill_name: "skill.safe-execution".to_owned()
        })
    );
    assert!(panel.state().unwrap().active_skills.to_vec().is_empty());
    assert!(format!("{action:?}").contains("mutation requested"));
}

#[test]
fn composer_skill_remove_directive_emits_typed_detach_without_local_mutation() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session_with_skills(
        "session-1".to_owned(),
        vec![
            "skill.safe-execution".to_owned(),
            "skill.codegen".to_owned(),
        ],
    ));
    panel
        .state_mut_for_test()
        .composer
        .insert_str("/skill -skill.safe-execution");

    let _ = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::Detach {
            skill_name: "skill.safe-execution".to_owned()
        })
    );
    assert_eq!(
        panel.state().unwrap().active_skills.to_vec(),
        vec![
            "skill.safe-execution".to_owned(),
            "skill.codegen".to_owned()
        ]
    );
}

#[test]
fn cli_skill_flag_reaches_submit_prompt() {
    let main = read("src/main.rs");
    let dashboard = read("src/dashboard/mod.rs");
    let lib = read("src/lib.rs");

    assert!(main.contains("cli.skill_names"));
    assert!(main.contains("Cli::try_parse_from"));
    assert!(dashboard.contains("ChatIntent::SubmitPrompt {"));
    assert!(dashboard.contains("skill_names"));
    assert!(dashboard.contains("ChatSessionDriver::new(endpoint.clone(), session_id.clone())"));
    assert!(dashboard.contains(".with_active_skills(skill_names)"));
    assert!(lib.contains("run_interactive_chat_terminal("));
    assert!(lib.contains("skill_names: Vec<String>"));
    assert!(lib.contains("for_session_with_skills(session_id.clone(), skill_names)"));
    assert!(lib.contains("run_dashboard_chat_script_with_skills_for_test"));
}

#[test]
fn confirmed_skill_directive_is_not_resent_as_prompt_override() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session("session-1".to_owned()));
    panel
        .state_mut_for_test()
        .composer
        .insert_str("/skill skill.safe-execution");
    let _ = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    panel
        .state_mut_for_test()
        .composer
        .insert_str("submit with selected skill");
    let _ = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::SubmitPrompt {
            prompt_text: "submit with selected skill".to_owned(),
            skill_names: vec![],
        })
    );
}

#[test]
fn dashboard_operator_m5_submit_intent_uses_initial_skills() {
    let mut panels = zen_agent_tui::dashboard::DashboardPanels::operator_m5(
        Some("session-1".to_owned()),
        vec!["skill.safe-execution".to_owned()],
    );
    panels.set_chat_snapshot(minimal_chat_workflow_snapshot("session-1"));
    panels.append_chat_composer_for_test("queued through dashboard");

    panels.queue_chat_submit_for_test().unwrap();

    assert_eq!(
        panels.take_chat_intent(),
        Some(ChatIntent::SubmitPrompt {
            prompt_text: "queued through dashboard".to_owned(),
            skill_names: vec!["skill.safe-execution".to_owned()],
        })
    );
}

#[test]
fn chat_header_warns_for_unknown_skill_without_blocking_submit() {
    let mut state = InteractiveChatState::for_session_with_skills(
        "session-1".to_owned(),
        vec!["skill.missing".to_owned()],
    );
    state.skill_warning_line = Some("unknown skills: skill.missing".to_owned());

    let rendered = render_chat_tab_lines(Some(&state), Some("session-1"), true, None).join("\n");

    assert!(rendered.contains("skills: skill.missing"));
    assert!(rendered.contains("skill warning: unknown skills: skill.missing"));
}

#[test]
fn skill_directive_defers_catalog_truth_to_typed_service_action() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session("session-1".to_owned()));
    panel.set_attachable_skill_names_for_test(vec!["skill.safe-execution".to_owned()]);
    panel
        .state_mut_for_test()
        .composer
        .insert_str("/skill skill.missing");
    let _ = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(panel.state().unwrap().skill_warning_line.as_deref(), None);
    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::AttachDirect {
            skill_name: "skill.missing".to_owned()
        })
    );
}
