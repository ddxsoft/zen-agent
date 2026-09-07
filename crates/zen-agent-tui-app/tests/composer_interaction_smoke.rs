use zen_agent_tui_app::app::{
    reduce, Action, AppNoticeCode, AppState, ComposerAction, FocusTarget, LocalSlashCommand,
    NavigationAction, OverlayKind, SubmissionState,
};
use zen_agent_tui_app::effect::{EffectCompletion, EffectResult};
use zen_agent_tui_app::input::{map_paste, ActionRegistry};
use zen_agent_tui_app::runtime::RuntimeInput;
use zen_agent_tui_app::widgets::display_window::display_window;

fn composer(action: ComposerAction) -> Action {
    Action::Composer(action)
}

fn assert_cursor_boundary(state: &AppState) {
    assert!(state.composer.cursor <= state.composer.buffer.len());
    assert!(state
        .composer
        .buffer
        .is_char_boundary(state.composer.cursor));
}

#[test]
fn multiline_editing_preserves_utf8_cursor_boundaries() {
    let mut state = AppState::default();
    for action in [
        ComposerAction::InsertText("甲\n🙂".to_owned()),
        ComposerAction::MoveLeft,
        ComposerAction::Backspace,
        ComposerAction::Delete,
    ] {
        reduce(&mut state, composer(action));
        assert_cursor_boundary(&state);
    }
    assert_eq!(state.composer.buffer, "甲");
}

#[test]
fn paste_is_one_action_and_preserves_newlines() {
    assert_eq!(
        map_paste("a\nb".to_owned()),
        Some(RuntimeInput::Action(composer(ComposerAction::Paste(
            "a\nb".to_owned()
        ))))
    );
}

#[test]
fn oversized_insert_and_paste_stop_at_65536_utf8_bytes() {
    for action in [
        ComposerAction::InsertText("🙂x".to_owned()),
        ComposerAction::Paste("🙂x".to_owned()),
    ] {
        let mut state = AppState::default();
        state.composer.buffer = "a".repeat(65_535);
        state.composer.cursor = state.composer.buffer.len();
        let before = state.composer.buffer.clone();

        reduce(&mut state, composer(action));

        assert_eq!(state.composer.buffer, before);
        assert_eq!(state.composer.buffer.len(), 65_535);
        assert_cursor_boundary(&state);
    }
}

#[test]
fn overflow_emits_visible_typed_notice() {
    let mut state = AppState::default();
    state.composer.buffer = "a".repeat(65_535);
    state.composer.cursor = state.composer.buffer.len();
    let before_len = state.notifications.len();

    reduce(
        &mut state,
        composer(ComposerAction::Paste("🙂x".to_owned())),
    );

    assert_eq!(state.notifications.len(), before_len + 1);
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::ComposerInputTruncated)
    );
}

#[test]
fn overlay_blocks_composer_mutation() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Help)),
    );
    let before = state.clone();

    let reduction = reduce(
        &mut state,
        composer(ComposerAction::Paste("blocked".to_owned())),
    );

    assert_eq!(state, before);
    assert!(!reduction.state_changed);
    assert!(reduction.effects.is_empty());
}

fn submit_and_reconcile(state: &mut AppState, text: &str) {
    reduce(
        state,
        composer(ComposerAction::ReplaceBuffer(text.to_owned())),
    );
    let submitted = reduce(
        state,
        composer(ComposerAction::Submit { skills: Vec::new() }),
    );
    let effect = submitted.effects.into_iter().next().expect("submit effect");
    reduce(
        state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: effect.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                disposition: zen_agent_tui_app::app::SubmitDisposition::Completed,
                pending_approval: None,
            },
        }),
    );
    assert_eq!(state.composer.submission, SubmissionState::Idle);
}

#[test]
fn successful_submit_records_nonempty_history_once() {
    let mut state = AppState::default();
    state.session.selected_session_id = Some("session-1".to_owned());

    for index in 0..65 {
        submit_and_reconcile(&mut state, &format!("entry-{index}"));
    }
    submit_and_reconcile(&mut state, "entry-64");

    assert_eq!(state.composer.history.entries.len(), 64);
    assert_eq!(
        state.composer.history.entries.front().map(String::as_str),
        Some("entry-1")
    );
    assert_eq!(
        state.composer.history.entries.back().map(String::as_str),
        Some("entry-64")
    );
}

#[test]
fn up_down_restore_saved_draft_and_never_cross_bounds() {
    let mut state = AppState::default();
    state.session.selected_session_id = Some("session-1".to_owned());
    submit_and_reconcile(&mut state, "first");
    submit_and_reconcile(&mut state, "second");
    reduce(
        &mut state,
        composer(ComposerAction::ReplaceBuffer("草稿🙂".to_owned())),
    );

    for expected in ["second", "first", "first"] {
        reduce(
            &mut state,
            Action::Navigation(NavigationAction::MovePrevious),
        );
        assert_eq!(state.composer.buffer, expected);
        assert_cursor_boundary(&state);
    }
    for expected in ["second", "草稿🙂", "草稿🙂"] {
        reduce(&mut state, Action::Navigation(NavigationAction::MoveNext));
        assert_eq!(state.composer.buffer, expected);
        assert_cursor_boundary(&state);
    }
    assert_eq!(state.composer.cursor, "草稿🙂".len());
}

#[test]
fn tab_accepts_local_slash_completion_before_focus_navigation() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        composer(ComposerAction::InsertText("/he".to_owned())),
    );

    reduce(&mut state, Action::Navigation(NavigationAction::FocusNext));

    assert_eq!(state.composer.buffer, "/help");
    assert_eq!(state.focus, FocusTarget::Composer);
}

#[test]
fn slash_candidates_are_bounded_and_come_from_action_registry() {
    let registry = ActionRegistry;
    let expected = registry.slash_candidates("/");
    let mut state = AppState::default();

    reduce(
        &mut state,
        composer(ComposerAction::InsertText("/".to_owned())),
    );

    let completion = state.composer.completion.as_ref().expect("completion");
    assert!(completion.candidates.len() <= 16);
    for candidate in &completion.candidates {
        assert!(expected.iter().any(|(command, _)| command == candidate));
    }
    assert_eq!(
        completion.candidates,
        vec![
            LocalSlashCommand::NewSession,
            LocalSlashCommand::Reconnect,
            LocalSlashCommand::Status,
            LocalSlashCommand::Tasks,
            LocalSlashCommand::Skills,
            LocalSlashCommand::Mcp,
            LocalSlashCommand::Channels,
            LocalSlashCommand::Diagnostics,
            LocalSlashCommand::Sessions,
            LocalSlashCommand::Context,
            LocalSlashCommand::Help,
            LocalSlashCommand::Clear,
        ]
    );
}

#[test]
fn non_slash_tab_keeps_existing_focus_next_behavior() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        composer(ComposerAction::InsertText("hello".to_owned())),
    );

    reduce(&mut state, Action::Navigation(NavigationAction::FocusNext));

    assert_eq!(state.focus, FocusTarget::Sessions);
}

#[test]
fn display_window_keeps_an_ascii_cursor_visible_at_line_end() {
    let window = display_window("0123456789abcdef", 16, 8);

    assert_eq!(window.text, "9abcdef");
    assert_eq!(window.start_column, 9);
    assert_eq!(window.cursor_column, 7);
}

#[test]
fn display_window_never_splits_wide_or_joined_graphemes() {
    let cjk = display_window("甲乙丙丁戊己", "甲乙丙丁戊己".len(), 6);
    assert_eq!(cjk.text, "戊己");
    assert_eq!(cjk.start_column, 8);
    assert_eq!(cjk.cursor_column, 4);

    let family = "a👨‍👩‍👧‍👦b";
    let cursor = "a👨‍👩‍👧‍👦".len();
    let emoji = display_window(family, cursor, 3);
    assert_eq!(emoji.text, "👨‍👩‍👧‍👦");
    assert_eq!(emoji.cursor_column, 2);
}

#[test]
fn display_window_moves_a_cursor_inside_a_grapheme_to_its_start() {
    let line = "x👍🏽y";
    let inside_modifier = "x👍".len();
    let window = display_window(line, inside_modifier, 8);

    assert_eq!(window.text, line);
    assert_eq!(window.cursor_column, 1);
}
