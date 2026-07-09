use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use zen_agent_tui::dashboard::DashboardTabPanel;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn identity(
    id: &str,
    adapter_id: &str,
    external_user_id: &str,
    workspace_id: &str,
) -> zen_agent_tui::client::ChannelIdentityBindingSnapshot {
    zen_agent_tui::client::ChannelIdentityBindingSnapshot {
        identity_binding_id: id.to_owned(),
        adapter_id: adapter_id.to_owned(),
        external_user_id: external_user_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        state: "REVIEW_NEEDED".to_owned(),
    }
}

fn thread(
    id: &str,
    adapter_id: &str,
    external_thread_id: &str,
    session_id: &str,
) -> zen_agent_tui::client::ChannelThreadBindingSnapshot {
    zen_agent_tui::client::ChannelThreadBindingSnapshot {
        thread_binding_id: id.to_owned(),
        adapter_id: adapter_id.to_owned(),
        external_thread_id: external_thread_id.to_owned(),
        session_id: session_id.to_owned(),
        state: "REVIEW_NEEDED".to_owned(),
    }
}

fn diagnostic(
    adapter_id: &str,
    external_user_id: &str,
    external_thread_id: &str,
    binding_decision_id: &str,
) -> zen_agent_tui::client::ChannelIngressDiagnosticSnapshot {
    zen_agent_tui::client::ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: format!("diag-{external_user_id}-{external_thread_id}"),
        adapter_id: adapter_id.to_owned(),
        external_message_id: "msg-1".to_owned(),
        external_thread_id: external_thread_id.to_owned(),
        external_user_id: external_user_id.to_owned(),
        binding_state: "REVIEW_NEEDED".to_owned(),
        duplicate_reason: String::new(),
        out_of_order_reason: String::new(),
        attachment_skipped_reason: String::new(),
        payload_hash: "sha256:abc".to_owned(),
        cursor: "cursor-1".to_owned(),
        received_at: "2026-07-09T00:00:00Z".to_owned(),
        normalized_at: "2026-07-09T00:00:00Z".to_owned(),
        binding_decision_id: binding_decision_id.to_owned(),
    }
}

fn decision(
    adapter_id: &str,
    external_user_id: &str,
    external_thread_id: &str,
) -> zen_agent_tui::client::ChannelBindingDecisionSnapshot {
    zen_agent_tui::client::ChannelBindingDecisionSnapshot {
        binding_decision_id: "decision-1".to_owned(),
        adapter_id: adapter_id.to_owned(),
        external_user_id: external_user_id.to_owned(),
        external_thread_id: external_thread_id.to_owned(),
        decision_kind: "PENDING".to_owned(),
        reason: "review".to_owned(),
        operator_id: "operator".to_owned(),
        created_at: "2026-07-09T00:00:00Z".to_owned(),
    }
}

fn channel_review_snapshot() -> zen_agent_tui::dashboard::channels_tab::ChannelReviewSnapshot {
    zen_agent_tui::dashboard::channels_tab::ChannelReviewSnapshot {
        bindings: zen_agent_tui::client::ChannelBindingsSnapshot {
            identity_bindings: vec![identity(
                "identity-1",
                "feishu.default",
                "ou_user_1",
                "workspace-1",
            )],
            thread_bindings: vec![thread(
                "thread-binding-1",
                "feishu.default",
                "thread-1",
                "session-1",
            )],
        },
        decisions: vec![decision("feishu.default", "ou_user_1", "thread-1")],
        diagnostics: vec![diagnostic(
            "feishu.default",
            "ou_user_1",
            "thread-1",
            "decision-1",
        )],
    }
}

fn multi_user_channel_review_snapshot(
) -> zen_agent_tui::dashboard::channels_tab::ChannelReviewSnapshot {
    zen_agent_tui::dashboard::channels_tab::ChannelReviewSnapshot {
        bindings: zen_agent_tui::client::ChannelBindingsSnapshot {
            identity_bindings: vec![
                identity("identity-alice", "feishu.default", "alice", "workspace-1"),
                identity("identity-bob", "feishu.default", "bob", "workspace-1"),
            ],
            thread_bindings: vec![
                thread(
                    "thread-binding-alice",
                    "feishu.default",
                    "thread-alice",
                    "session-alice",
                ),
                thread(
                    "thread-binding-bob",
                    "feishu.default",
                    "thread-bob",
                    "session-bob",
                ),
            ],
        },
        decisions: vec![],
        diagnostics: vec![
            diagnostic("feishu.default", "alice", "thread-alice", ""),
            diagnostic("feishu.default", "bob", "thread-bob", ""),
        ],
    }
}

#[test]
fn channel_rows_use_snapshot_workspace_for_review_intents() {
    let snapshot = channel_review_snapshot();
    let rows = zen_agent_tui::dashboard::channels_tab::compose_channel_review_rows(
        &snapshot.bindings,
        &snapshot.decisions,
        &snapshot.diagnostics,
    );

    let row = rows
        .iter()
        .find(|row| row.external_user_id.as_deref() == Some("ou_user_1"))
        .unwrap();
    assert_eq!(row.workspace_id.as_deref(), Some("workspace-1"));
    assert_eq!(row.external_thread_id.as_deref(), Some("thread-1"));
    assert_eq!(row.session_id.as_deref(), Some("session-1"));
    assert!(row.can_review());
}

#[test]
fn channels_tab_approve_key_opens_confirm_then_queues_snapshot_intent() {
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(channel_review_snapshot());
    assert_eq!(
        tab.handle_key(key(KeyCode::Char('a'), KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("confirm approve channel binding".to_owned())
    );
    assert_eq!(
        tab.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("queued channel approve".to_owned())
    );

    let intent = tab.take_pending_intent().unwrap();
    assert_eq!(intent.adapter_id(), "feishu.default");
    assert_eq!(intent.external_user_id(), Some("ou_user_1"));
    assert_eq!(intent.external_thread_id(), Some("thread-1"));
    assert_eq!(intent.workspace_id(), Some("workspace-1"));
}

#[test]
fn channels_tab_reject_key_queues_snapshot_intent_after_confirm() {
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(channel_review_snapshot());
    let _ = tab.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(
        tab.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("queued channel reject".to_owned())
    );

    let intent = tab.take_pending_intent().unwrap();
    assert_eq!(intent.external_user_id(), Some("ou_user_1"));
    assert_eq!(intent.external_thread_id(), Some("thread-1"));
    assert_eq!(intent.workspace_id(), Some("workspace-1"));
}

#[test]
fn channels_tab_reset_disabled_when_binding_id_is_absent() {
    let mut snapshot = channel_review_snapshot();
    snapshot.bindings.identity_bindings[0].identity_binding_id.clear();
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(snapshot);

    assert_eq!(
        tab.handle_key(key(KeyCode::Char('r'), KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status(
            "channel reset unavailable for selected row".to_owned()
        )
    );
    assert!(tab.take_pending_intent().is_none());
}

#[test]
fn channels_tab_filter_mode_limits_rendered_rows() {
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(multi_user_channel_review_snapshot());

    let _ = tab.handle_key(key(KeyCode::Char('/'), KeyModifiers::NONE));
    let _ = tab.handle_key(key(KeyCode::Char('b'), KeyModifiers::NONE));
    let rendered = tab
        .draw_lines(&zen_agent_tui::dashboard::DashboardState::new(
            "http://127.0.0.1:50051".to_owned(),
            zen_agent_tui::dashboard::DashboardTab::Channels,
            None,
        ))
        .join("\n");

    assert!(rendered.contains("bob"));
    assert!(!rendered.contains("alice"));
}

#[test]
fn channels_tab_enter_opens_detail_for_selected_row() {
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(channel_review_snapshot());

    assert_eq!(
        tab.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("opened channel detail".to_owned())
    );
    let rendered = tab
        .draw_lines(&zen_agent_tui::dashboard::DashboardState::new(
            "http://127.0.0.1:50051".to_owned(),
            zen_agent_tui::dashboard::DashboardTab::Channels,
            None,
        ))
        .join("\n");
    assert!(rendered.contains("Channel Detail"));
    assert!(rendered.contains("workspace_id: workspace-1"));
}

#[test]
fn channels_tab_redacts_rendered_sensitive_values() {
    let mut snapshot = channel_review_snapshot();
    snapshot.bindings.identity_bindings[0].external_user_id =
        "Bearer secret-token password=plain".to_owned();
    snapshot.diagnostics[0].external_user_id = "Bearer secret-token password=plain".to_owned();
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(snapshot);

    let rendered = tab
        .draw_lines(&zen_agent_tui::dashboard::DashboardState::new(
            "http://127.0.0.1:50051".to_owned(),
            zen_agent_tui::dashboard::DashboardTab::Channels,
            None,
        ))
        .join("\n");

    assert!(rendered.contains("REDACTED"));
    assert!(!rendered.contains("secret-token"));
    assert!(!rendered.contains("password=plain"));
}

#[test]
fn channel_review_intent_disabled_without_diagnostic_user_thread_pair() {
    let mut snapshot = channel_review_snapshot();
    snapshot.diagnostics.clear();
    let rows = zen_agent_tui::dashboard::channels_tab::compose_channel_review_rows(
        &snapshot.bindings,
        &snapshot.decisions,
        &snapshot.diagnostics,
    );

    let row = rows
        .iter()
        .find(|row| row.external_user_id.as_deref() == Some("ou_user_1"))
        .unwrap();
    assert_eq!(row.external_thread_id.as_deref(), None);
    assert!(!row.can_review());
}

#[test]
fn channel_review_rows_do_not_cross_pair_multiple_users_and_threads() {
    let snapshot = multi_user_channel_review_snapshot();
    let rows = zen_agent_tui::dashboard::channels_tab::compose_channel_review_rows(
        &snapshot.bindings,
        &snapshot.decisions,
        &snapshot.diagnostics,
    );

    let alice = rows
        .iter()
        .find(|row| row.external_user_id.as_deref() == Some("alice"))
        .unwrap();
    let bob = rows
        .iter()
        .find(|row| row.external_user_id.as_deref() == Some("bob"))
        .unwrap();
    assert_eq!(alice.external_thread_id.as_deref(), Some("thread-alice"));
    assert_eq!(bob.external_thread_id.as_deref(), Some("thread-bob"));
    assert_ne!(alice.external_thread_id, bob.external_thread_id);
}
