use ratatui::backend::TestBackend;
use ratatui::layout::{Position, Rect};
use ratatui::Terminal;
use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, ErrorBlock, MessageBlock, NoticeBlock,
    Sensitivity, TaskStatusBlock, ToolCallBlock, UnknownBlock,
};
use zen_agent_tui_app::app::{
    reduce, Action, AppNotice, AppNoticeCode, AppState, ConnectionState, ConversationBlock,
    FocusTarget, Overlay, OverlayKind, PendingUserProjection, RecoveryState, SessionLoading,
    SessionSummary, SkillSummary, SubmissionState, TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::{EffectId, EffectScope};
use zen_agent_tui_app::input::ActionRegistry;
use zen_agent_tui_app::layout::{ChatLayout, ChatLayoutMode, LayoutContext};
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};
use zen_agent_tui_app::theme::{ColorDepth, Theme};
use zen_agent_tui_app::widgets::{render_shell_regions, RenderContext};

const SECRET_SENTINEL: &str = "M4_CHAT_SECRET_MUST_NOT_RENDER";

fn meta(id: &str, revision: u64) -> BlockMeta {
    BlockMeta {
        id: BlockId(id.to_owned()),
        revision,
        stream_key: None,
        sequence_no: Some(revision),
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    }
}

fn message(id: &str, revision: u64, text: &str, assistant: bool) -> ConversationBlock {
    let block = MessageBlock {
        meta: meta(id, revision),
        text: text.to_owned(),
    };
    if assistant {
        ConversationBlock::Assistant(block)
    } else {
        ConversationBlock::User(block)
    }
}

fn notice(id: &str, code: &str) -> ConversationBlock {
    ConversationBlock::Notice(NoticeBlock {
        meta: meta(id, 1),
        code: code.to_owned(),
    })
}

fn capabilities(border_set: BorderSet) -> TerminalCapabilities {
    TerminalCapabilities {
        stdout_is_terminal: true,
        unicode: border_set == BorderSet::Unicode,
        border_set,
        color_depth: ColorDepth::Ansi16,
    }
}

fn draw_state(
    state: &AppState,
    width: u16,
    height: u16,
    border_set: BorderSet,
    initial_cursor: Option<Position>,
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
        endpoint_label: "api.example.com:443",
    };
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal should build");
    if let Some(position) = initial_cursor {
        terminal
            .set_cursor_position(position)
            .expect("initial cursor should set");
    }
    terminal
        .draw(|frame| render_shell_regions(frame, &prepared, &layout, &context))
        .expect("chat preview should render");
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

fn normalized_snapshot(terminal: &Terminal<TestBackend>) -> String {
    let normalized = rendered_text(terminal)
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    format!("{normalized}\n")
}

#[test]
fn conversation_window_selects_only_visible_blocks_and_scrolls_toward_older() {
    let mut state = AppState::default();
    state.focus = FocusTarget::Conversation;
    state.conversation.scrollback.replace_all(
        (0..12)
            .map(|index| {
                message(
                    &format!("m-{index}"),
                    index,
                    &format!("message-{index}"),
                    true,
                )
            })
            .collect(),
    );

    let (latest, layout) = draw_state(&state, 100, 12, BorderSet::Ascii, None);
    let rendered = rendered_text(&latest);
    let viewport_rows = usize::from(
        layout
            .conversation
            .expect("conversation rect")
            .height
            .saturating_sub(2),
    );
    assert!(rendered.contains("message-11"));
    assert!(rendered.contains(&format!("message-{}", 12 - viewport_rows)));
    assert!(!rendered.contains(&format!("message-{}", 11 - viewport_rows)));

    state.conversation.scrollback.resize(20, 1);
    state.conversation.scrollback.scroll_by_rows(99);
    let (older, _) = draw_state(&state, 100, 12, BorderSet::Ascii, None);
    let rendered = rendered_text(&older);
    assert!(rendered.contains("message-0"));
    assert!(!rendered.contains("message-11"));
}

#[test]
fn virtual_window_paints_only_visible_tail_and_reports_unseen_blocks() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 100,
            height: 30,
        }),
    );
    state.conversation.scrollback.replace_all(
        (0..10_000)
            .map(|index| {
                message(
                    &format!("virtual-{index}"),
                    1,
                    &format!("message-{index}"),
                    true,
                )
            })
            .collect(),
    );

    let visible = state
        .conversation
        .scrollback
        .viewport
        .visible_range(&state.conversation.scrollback.index);
    assert!(visible.paint_segments.len() <= 30 + 64);
    assert!(visible.paint_segments.len() < 10_000);
    let (latest, _) = draw_state(&state, 100, 30, BorderSet::Ascii, None);
    let rendered = rendered_text(&latest);
    assert!(rendered.contains("message-9999"));
    assert!(!rendered.contains("message-0"));

    state.conversation.scrollback.scroll_by_rows(3);
    for index in 10_000..10_003 {
        state.conversation.scrollback.upsert(message(
            &format!("virtual-{index}"),
            1,
            &format!("message-{index}"),
            true,
        ));
    }
    let (upscrolled, _) = draw_state(&state, 100, 30, BorderSet::Ascii, None);
    assert!(rendered_text(&upscrolled).contains("3 new blocks"));
}

#[test]
fn conversation_formats_safe_variants_pending_and_reconciliation_without_duplication() {
    let mut state = AppState::default();
    state.conversation.scrollback.replace_all(vec![
        message("user", 1, "reconciled text", false),
        ConversationBlock::Reasoning(zen_agent_presentation::ReasoningBlock {
            meta: meta("reason", 1),
            text: "safe\u{1b}reason".to_owned(),
        }),
        notice("omitted", "older_preview_blocks_omitted"),
        notice("notice", "SAFE_NOTICE"),
        ConversationBlock::Error(ErrorBlock {
            meta: meta("error", 1),
            code: "SAFE_ERROR".to_owned(),
        }),
        ConversationBlock::Unknown(UnknownBlock {
            meta: meta("unknown", 1),
            event_type: format!("Diagnostics-{SECRET_SENTINEL}"),
            omission_marker: "[safe unknown omitted]".to_owned(),
        }),
    ]);
    state.conversation.pending_user = Some(PendingUserProjection {
        effect_id: EffectId(7),
        scope: EffectScope::root(),
        text: "pending text".to_owned(),
        refresh_sessions_on_success: false,
    });
    let (pending, _) = draw_state(&state, 100, 30, BorderSet::Unicode, None);
    let rendered = rendered_text(&pending);
    for expected in [
        "you reconciled text",
        "reason · collapsed",
        "notice older_preview_blocks_omitted",
        "notice SAFE_NOTICE",
        "error SAFE_ERROR",
        "omitted",
        "[safe unknown omitted]",
        "pending pending text",
    ] {
        assert!(rendered.contains(expected), "missing {expected:?}");
    }
    assert!(!rendered.contains(SECRET_SENTINEL));
    assert!(!rendered.contains("Diagnostics"));

    state.conversation.pending_user = None;
    let (reconciled, _) = draw_state(&state, 100, 30, BorderSet::Unicode, None);
    let rendered = rendered_text(&reconciled);
    assert_eq!(rendered.matches("reconciled text").count(), 1);
    assert!(!rendered.contains("pending pending text"));
}

#[test]
fn conversation_shows_loading_copy_while_the_selected_session_is_loading() {
    let mut state = AppState::default();
    state.session.loading = SessionLoading::LoadingSelected;
    let (terminal, _) = draw_state(&state, 100, 26, BorderSet::Unicode, None);
    let rendered = rendered_text(&terminal);
    assert!(rendered.contains("Loading selected session"));
    assert!(!rendered.contains("No conversation yet"));
}

#[test]
fn composer_renders_hint_multiline_utf8_cursor_and_submission_labels() {
    let state = AppState::default();
    let (empty, _) = draw_state(&state, 100, 26, BorderSet::Unicode, None);
    assert!(rendered_text(&empty).contains("Type a message"));

    let mut state = AppState::default();
    state.composer.buffer = "你\n好".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    state.composer.submission = SubmissionState::Pending {
        effect_id: EffectId(8),
    };
    let (mut terminal, layout) = draw_state(&state, 100, 26, BorderSet::Unicode, None);
    let composer = layout.composer.expect("composer rect");
    let rendered = rendered_text(&terminal);
    assert!(rendered.contains('你'));
    assert!(rendered.contains('好'));
    assert!(rendered.contains("Composer · pending"));
    terminal.backend_mut().assert_cursor_position(Position::new(
        composer.x.saturating_add(3),
        composer.y.saturating_add(2),
    ));

    state.composer.interrupt_pending = true;
    let (interrupting, _) = draw_state(&state, 100, 26, BorderSet::Unicode, None);
    assert!(rendered_text(&interrupting).contains("Composer · interrupting"));
}

#[test]
fn composer_scrolls_a_long_line_to_keep_the_cursor_visible() {
    let mut state = AppState::default();
    state.composer.buffer = "0123456789abcdefghijklmnopqrstuv".to_owned();
    state.composer.cursor = state.composer.buffer.len();

    let (mut terminal, layout) = draw_state(&state, 24, 10, BorderSet::Ascii, None);
    let composer = layout.composer.expect("composer rect");
    let inner_width = composer.width.saturating_sub(2);
    let visible_capacity = usize::from(inner_width.saturating_sub(1));
    let expected_suffix = &state.composer.buffer[state.composer.buffer.len() - visible_capacity..];

    assert!(rendered_text(&terminal).contains(expected_suffix));
    terminal.backend_mut().assert_cursor_position(Position::new(
        composer
            .x
            .saturating_add(1)
            .saturating_add(inner_width.saturating_sub(1)),
        composer.y.saturating_add(1),
    ));
}

#[test]
fn short_composer_uses_current_line_and_overlay_suppresses_cursor_move() {
    let mut state = AppState::default();
    state.composer.buffer = "hidden first line\nvisible current".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let (short, layout) = draw_state(&state, 60, 10, BorderSet::Ascii, None);
    assert_eq!(layout.mode, ChatLayoutMode::Short);
    let rendered = rendered_text(&short);
    assert!(rendered.contains("visible current"));
    assert!(!rendered.contains("hidden first line"));

    state.overlay = Some(Overlay::new(OverlayKind::Help, FocusTarget::Composer));
    let sentinel = Position::new(59, 9);
    let (mut layered, _) = draw_state(&state, 60, 10, BorderSet::Ascii, Some(sentinel));
    layered.backend_mut().assert_cursor_position(sentinel);
}

fn representative_state() -> AppState {
    let mut state = AppState::default();
    state.connection = ConnectionState::Connected;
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
    state.conversation.scrollback.replace_all(vec![
        message("user-1", 1, "Show the safe preview", false),
        message("assistant-1", 2, "Streaming answer revision two", true),
        notice("notice-1", "SAFE_PREVIEW_READY"),
    ]);
    state.context.task = Some(TaskStatusBlock {
        meta: meta("task", 1),
        task_id: "task-preview".to_owned(),
        state: "running".to_owned(),
        fields: Vec::new(),
    });
    state.context.tool = Some(ToolCallBlock {
        meta: meta("tool", 1),
        tool_name: "safe-tool".to_owned(),
        state: "running".to_owned(),
        summary: "bounded summary".to_owned(),
    });
    state.context.skills = vec![SkillSummary {
        name: "safe-skill".to_owned(),
        state: "ready".to_owned(),
    }];
    state.context.approval = Some(ApprovalBlock {
        meta: meta("approval", 1),
        request_digest: "safe-digest".to_owned(),
        state: "pending".to_owned(),
        summary: "review in legacy".to_owned(),
        reason_code: None,
        fields: Vec::new(),
    });
    state
}

fn assert_snapshot(name: &str, actual: String, expected: &str) {
    assert_eq!(
        actual,
        expected.replace("\r\n", "\n"),
        "snapshot {name} changed"
    );
    assert!(!actual.contains(SECRET_SENTINEL));
}

#[test]
fn wide_snapshot() {
    let mut state = representative_state();
    state.conversation.pending_user = Some(PendingUserProjection {
        effect_id: EffectId(10),
        scope: EffectScope {
            generation: 0,
            session_id: Some("session-a".to_owned()),
        },
        text: "Pending local message".to_owned(),
        refresh_sessions_on_success: false,
    });
    state.composer.submission = SubmissionState::Pending {
        effect_id: EffectId(10),
    };
    let (terminal, _) = draw_state(&state, 140, 30, BorderSet::Unicode, None);
    assert_snapshot(
        "wide",
        normalized_snapshot(&terminal),
        include_str!("fixtures/chat_preview/wide.txt"),
    );
}

#[test]
fn medium_snapshot() {
    let mut state = representative_state();
    state.connection = ConnectionState::Degraded;
    state.session.watch_mode = WatchMode::Poll;
    state.session.recovery = RecoveryState::Resyncing;
    state.overlay = Some(Overlay::new(OverlayKind::Sessions, FocusTarget::Composer));
    let (terminal, _) = draw_state(&state, 100, 26, BorderSet::Ascii, None);
    assert_snapshot(
        "medium",
        normalized_snapshot(&terminal),
        include_str!("fixtures/chat_preview/medium.txt"),
    );
}

#[test]
fn compact_snapshot() {
    let mut state = representative_state();
    state.overlay = Some(Overlay::new(OverlayKind::Command, FocusTarget::Composer));
    let (terminal, _) = draw_state(&state, 72, 20, BorderSet::Unicode, None);
    assert_snapshot(
        "compact",
        normalized_snapshot(&terminal),
        include_str!("fixtures/chat_preview/compact.txt"),
    );
}

#[test]
fn short_snapshot() {
    let mut state = representative_state();
    state.context = Default::default();
    state.composer.buffer = "first line\nsecond line".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    state.composer.submission = SubmissionState::Pending {
        effect_id: EffectId(11),
    };
    state.composer.interrupt_pending = true;
    state.notifications.push(AppNotice {
        code: AppNoticeCode::UseCtrlQToQuit,
    });
    let (terminal, _) = draw_state(&state, 60, 10, BorderSet::Ascii, None);
    assert_snapshot(
        "short",
        normalized_snapshot(&terminal),
        include_str!("fixtures/chat_preview/short.txt"),
    );
}

#[test]
fn capability_change_rekeys_layout_and_preserves_source_anchor() {
    let mut state = AppState::default();
    state.conversation.scrollback.resize(20, 2);
    state.conversation.scrollback.replace_all(
        (0..8)
            .map(|index| message(&format!("message-{index}"), 1, "one\ntwo", true))
            .collect(),
    );
    state.conversation.scrollback.scroll_by_rows(5);
    let before = state
        .conversation
        .scrollback
        .viewport
        .anchor()
        .cloned()
        .expect("upscrolled source anchor");
    let reduction = reduce(
        &mut state,
        Action::Terminal(TerminalAction::RenderProfileChanged {
            theme_id: 1,
            color_depth: ColorDepth::NoColor.cache_code(),
        }),
    );
    assert!(reduction.state_changed);
    assert_eq!(state.conversation.scrollback.layout.theme_id, 1);
    assert_eq!(state.conversation.scrollback.layout.color_depth, 0);
    assert_eq!(
        state.conversation.scrollback.viewport.anchor(),
        Some(&before)
    );
}

#[test]
fn widget_paints_cached_semantic_rows_for_visible_segments() {
    let mut state = AppState::default();
    state
        .conversation
        .scrollback
        .replace_all(vec![ConversationBlock::ToolCall(ToolCallBlock {
            meta: meta("tool-semantic", 1),
            tool_name: "shell".to_owned(),
            state: "RUNNING".to_owned(),
            summary: "safe summary".to_owned(),
        })]);
    state
        .conversation
        .scrollback
        .toggle_fold(BlockId("tool-semantic".to_owned()));
    let (terminal, _) = draw_state(&state, 100, 20, BorderSet::Unicode, None);
    let rendered = rendered_text(&terminal);
    assert!(rendered.contains("tool shell · RUNNING"), "{rendered}");
    assert!(rendered.contains("safe summary"), "{rendered}");
}

#[test]
fn unknown_color_depth_code_is_a_typed_invalid_action_without_profile_fallback() {
    let mut state = AppState::default();
    let before = state.conversation.scrollback.layout;
    let reduction = reduce(
        &mut state,
        Action::Terminal(TerminalAction::RenderProfileChanged {
            theme_id: 99,
            color_depth: u8::MAX,
        }),
    );
    assert!(reduction.state_changed);
    assert_eq!(state.conversation.scrollback.layout, before);
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::InvalidAction)
    );
}
