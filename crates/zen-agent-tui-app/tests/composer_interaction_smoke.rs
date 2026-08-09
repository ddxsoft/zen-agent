use zen_agent_tui_app::app::{
    reduce, Action, AppNoticeCode, AppState, ComposerAction, NavigationAction, OverlayKind,
};
use zen_agent_tui_app::input::map_paste;
use zen_agent_tui_app::runtime::RuntimeInput;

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
