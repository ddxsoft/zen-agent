use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, NoticeBlock, PresentationField,
    Sensitivity, TaskStatusBlock, ToolCallBlock,
};
use zen_agent_tui_app::app::{
    AppNotice, AppNoticeCode, AppState, ConnectionState, ConversationBlock, FocusTarget, Overlay,
    OverlayKind, RecoveryState, SessionLoading, SessionSummary, SkillSummary, SubmissionState,
    WatchMode,
};
use zen_agent_tui_app::effect::EffectId;
use zen_agent_tui_app::input::ActionRegistry;
use zen_agent_tui_app::layout::{ChatLayout, LayoutContext};
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};
use zen_agent_tui_app::theme::{ColorDepth, Theme};
use zen_agent_tui_app::widgets::{render_shell_regions, safe_endpoint_label, RenderContext};

const SECRET_SENTINEL: &str = "M4_SECRET_SENTINEL_MUST_NOT_RENDER";

fn capabilities(border_set: BorderSet) -> TerminalCapabilities {
    TerminalCapabilities {
        stdout_is_terminal: true,
        unicode: border_set == BorderSet::Unicode,
        border_set,
        color_depth: ColorDepth::Ansi16,
    }
}

fn render_state(
    state: &AppState,
    width: u16,
    height: u16,
    endpoint_label: &str,
    border_set: BorderSet,
) -> (Terminal<TestBackend>, ChatLayout) {
    let overlay = state.overlay.map(|overlay| overlay.kind);
    let layout = ChatLayout::compute(Rect::new(0, 0, width, height), &LayoutContext { overlay });
    let mut prepared = state.clone();
    let (inner_width, inner_height) = layout
        .conversation
        .map(|area| (area.width.saturating_sub(2), area.height.saturating_sub(2)))
        .unwrap_or((0, 0));
    prepared.conversation.scrollback.set_render_profile(
        Theme::default_dark().id(),
        capabilities(border_set).color_depth,
    );
    prepared
        .conversation
        .scrollback
        .resize(inner_width, inner_height);
    let registry = ActionRegistry;
    let context = RenderContext {
        capabilities: capabilities(border_set),
        theme: Theme::default_dark(),
        registry: &registry,
        workspace_label: "current",
        endpoint_label,
    };
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal should build");
    terminal
        .draw(|frame| render_shell_regions(frame, &prepared, &layout, &context))
        .expect("shell should render");
    (terminal, layout)
}

fn rendered_text(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn overlay_rows(terminal: &Terminal<TestBackend>, rect: Rect) -> Vec<String> {
    let buffer = terminal.backend().buffer();
    let buffer_width = usize::from(buffer.area.width);
    let left = usize::from(rect.x.saturating_add(1));
    let right = usize::from(rect.right().saturating_sub(1));
    (rect.y.saturating_add(1)..rect.bottom().saturating_sub(1))
        .map(|y| {
            let start = usize::from(y) * buffer_width + left;
            let end = usize::from(y) * buffer_width + right;
            buffer.content()[start..end]
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .filter(|row| !row.is_empty())
        .collect()
}

fn secret_meta() -> BlockMeta {
    BlockMeta {
        id: BlockId(SECRET_SENTINEL.to_owned()),
        revision: 7,
        stream_key: None,
        sequence_no: Some(99),
        occurred_at: Some("latest_provider_error_message".to_owned()),
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    }
}

fn context_rich_state() -> AppState {
    let mut state = AppState::default();
    state.connection = ConnectionState::Connected;
    state.focus = FocusTarget::Composer;
    state.session.summaries = vec![SessionSummary {
        session_id: "session-42".to_owned(),
        title: "Primary session".to_owned(),
    }];
    state.session.highlighted_index = Some(0);
    state.session.selected_session_id = Some("session-42".to_owned());
    state.session.watch_mode = WatchMode::Poll;
    state.session.recovery = RecoveryState::Resyncing;
    state.context.task = Some(TaskStatusBlock {
        meta: secret_meta(),
        task_id: "task-42".to_owned(),
        state: "running".to_owned(),
        fields: vec![PresentationField {
            key: "Diagnostics",
            value: SECRET_SENTINEL.to_owned(),
        }],
    });
    state.context.tool = Some(ToolCallBlock {
        meta: secret_meta(),
        tool_name: "safe-tool".to_owned(),
        state: "running".to_owned(),
        summary: "safe tool summary".to_owned(),
    });
    state.context.skills = vec![SkillSummary {
        name: "safe-skill".to_owned(),
        state: "ready".to_owned(),
    }];
    state.context.approval = Some(ApprovalBlock {
        meta: secret_meta(),
        request_digest: SECRET_SENTINEL.to_owned(),
        state: "pending".to_owned(),
        summary: "safe approval summary".to_owned(),
        reason_code: Some("latest_provider_error_message".to_owned()),
        fields: vec![PresentationField {
            key: "Diagnostics",
            value: SECRET_SENTINEL.to_owned(),
        }],
    });
    state
}

#[test]
fn header_and_context_render_only_allowlisted_typed_labels() {
    let state = context_rich_state();
    let endpoint = safe_endpoint_label("https://api.example.com:443/");
    let (terminal, _) = render_state(&state, 220, 30, &endpoint, BorderSet::Unicode);
    let rendered = rendered_text(&terminal);

    for expected in [
        "Zen Agent",
        "connection: connected",
        "session: Primary session",
        "watch: poll",
        "recovery: resyncing",
        "task: task-42 running",
        "workspace: current",
        "endpoint: api.example.com:443",
        "task: task-42 [running]",
        "tool: safe-tool [running] safe tool summary",
        "skill: safe-skill [ready]",
        "approval: [pending] safe approval summary",
    ] {
        assert!(rendered.contains(expected), "missing {expected:?}");
    }
    assert!(!rendered.contains(SECRET_SENTINEL));
    assert!(!rendered.contains("latest_provider_error_message"));
    assert!(!rendered.contains("Diagnostics"));
}

#[test]
fn sessions_render_loading_empty_highlight_and_selected_postures() {
    let mut state = AppState::default();
    state.session.loading = SessionLoading::Listing;
    let (terminal, _) = render_state(&state, 140, 30, "configured", BorderSet::Ascii);
    assert!(rendered_text(&terminal).contains("Loading sessions"));

    state.session.loading = SessionLoading::Idle;
    let (terminal, _) = render_state(&state, 140, 30, "configured", BorderSet::Ascii);
    assert!(rendered_text(&terminal).contains("No sessions"));

    state.session.summaries = vec![
        SessionSummary {
            session_id: "session-a".to_owned(),
            title: "Alpha".to_owned(),
        },
        SessionSummary {
            session_id: "session-b".to_owned(),
            title: "Beta".to_owned(),
        },
    ];
    state.session.highlighted_index = Some(1);
    state.session.selected_session_id = Some("session-a".to_owned());
    let (terminal, _) = render_state(&state, 140, 30, "configured", BorderSet::Ascii);
    let rendered = rendered_text(&terminal);
    assert!(rendered.contains(" * Alpha"));
    assert!(rendered.contains(">  Beta"));
    assert_eq!(rendered.matches('>').count(), 1);
    assert_eq!(rendered.matches('*').count(), 1);
    assert!(rendered.contains('+'));
}

#[test]
fn sessions_window_follows_an_offscreen_highlight() {
    let mut state = AppState::default();
    state.session.summaries = (0..50)
        .map(|index| SessionSummary {
            session_id: format!("session-{index}"),
            title: format!("Session {index}"),
        })
        .collect();
    state.session.highlighted_index = Some(40);

    let (terminal, _) = render_state(&state, 140, 16, "configured", BorderSet::Ascii);
    let rendered = rendered_text(&terminal);

    assert!(rendered.contains(">  Session 40"), "{rendered}");
    assert!(!rendered.contains("Session 0"), "{rendered}");
}

#[test]
fn empty_context_and_status_postures_remain_concise_and_typed() {
    let mut state = AppState::default();
    state.composer.submission = SubmissionState::Pending {
        effect_id: EffectId(9),
    };
    state.composer.interrupt_pending = true;
    state.notifications.push(AppNotice {
        code: AppNoticeCode::SequenceGap,
    });
    let (terminal, _) = render_state(&state, 220, 30, "configured", BorderSet::Unicode);
    let rendered = rendered_text(&terminal);

    for expected in [
        "No active context",
        "focus: composer",
        "follow: latest",
        "submission: interrupting",
        "notice: sequence_gap",
        "Tab focus",
        "Ctrl+K commands",
        "F1 help",
        "Ctrl+Q quit",
    ] {
        assert!(rendered.contains(expected), "missing {expected:?}");
    }

    state.conversation.scrollback.resize(20, 1);
    state.conversation.scrollback.replace_all(
        (0..20)
            .map(|index| {
                ConversationBlock::Notice(NoticeBlock {
                    meta: BlockMeta {
                        id: BlockId(format!("scroll-{index}")),
                        revision: 1,
                        stream_key: None,
                        sequence_no: None,
                        occurred_at: None,
                        sensitivity: Sensitivity::OperatorSafe,
                        collapse: CollapsePosture::NeverCollapse,
                    },
                    code: "text".to_owned(),
                })
            })
            .collect(),
    );
    state.conversation.scrollback.scroll_by_rows(8);
    state.composer.interrupt_pending = false;
    let (terminal, _) = render_state(&state, 140, 30, "configured", BorderSet::Unicode);
    let rendered = rendered_text(&terminal);
    assert!(rendered.contains("scroll row:"));
    assert!(rendered.contains("submission: pending"));
}

#[test]
fn registry_overlays_are_exact_descriptor_projections() {
    let registry = ActionRegistry;
    for (kind, expected) in [
        (OverlayKind::Command, registry.command_rows()),
        (OverlayKind::Help, registry.help_rows()),
    ] {
        let mut state = AppState::default();
        state.overlay = Some(Overlay::new(kind, FocusTarget::Composer));
        let (terminal, layout) = render_state(&state, 140, 30, "configured", BorderSet::Unicode);
        let rows = overlay_rows(&terminal, layout.overlay.expect("registry overlay rect"));
        let expected = expected
            .into_iter()
            .map(|(key, label)| format!("{key}  {label}"))
            .collect::<Vec<_>>();
        assert_eq!(rows, expected);
    }
}

#[test]
fn endpoint_sanitizer_rejects_secret_bearing_or_ambiguous_inputs() {
    assert_eq!(
        safe_endpoint_label("https://api.example.com:443/"),
        "api.example.com:443"
    );
    assert_eq!(
        safe_endpoint_label("http://127.0.0.1:50051"),
        "127.0.0.1:50051"
    );
    assert_eq!(safe_endpoint_label("https://localhost/"), "localhost");

    for endpoint in [
        format!("https://{SECRET_SENTINEL}@example.com/"),
        format!("https://example.com/{SECRET_SENTINEL}"),
        format!("https://example.com/?secret={SECRET_SENTINEL}"),
        format!("https://example.com/#{SECRET_SENTINEL}"),
        format!("grpc://example.com/{SECRET_SENTINEL}"),
        "https://example.com:abc/".to_owned(),
        "https:///".to_owned(),
        "https://example.com /".to_owned(),
        "https://example.com/\n".to_owned(),
    ] {
        let label = safe_endpoint_label(&endpoint);
        assert_eq!(label, "configured", "endpoint {endpoint:?}");
        assert!(!label.contains(SECRET_SENTINEL));
    }
}
