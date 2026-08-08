use zen_agent_tui_app::app::{
    reduce, Action, AppNoticeCode, AppState, ComposerAction, ConnectionState, FocusTarget,
    NavigationAction, OverlayKind, ServiceAction, SessionAction,
};
use zen_agent_tui_app::effect::EffectKind;

#[test]
fn focus_cycles_and_overlay_restores_previous_focus() {
    let mut state = AppState::default();

    reduce(&mut state, Action::Navigation(NavigationAction::FocusNext));
    assert_eq!(state.focus, FocusTarget::Sessions);

    reduce(
        &mut state,
        Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Help)),
    );
    reduce(&mut state, Action::Navigation(NavigationAction::FocusNext));
    assert_eq!(state.focus, FocusTarget::Sessions);

    reduce(
        &mut state,
        Action::Navigation(NavigationAction::CloseOverlay),
    );
    reduce(
        &mut state,
        Action::Navigation(NavigationAction::FocusPrevious),
    );
    assert_eq!(state.focus, FocusTarget::Composer);
    assert_eq!(state.overlay, None);
    assert!(state.validate().is_ok());
}

#[test]
fn submit_without_session_is_a_typed_invalid_action_notice() {
    let mut state = AppState::default();
    state.composer.buffer = "hello".to_owned();
    state.composer.cursor = state.composer.buffer.len();

    let reduction = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );

    assert!(reduction.state_changed);
    assert!(reduction.effects.is_empty());
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::InvalidAction)
    );
}

#[test]
fn session_switch_increments_generation_and_emits_cancel_then_load() {
    let mut state = AppState::default();
    let old_scope = state.effect_scope();

    let reduction = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-2".to_owned())),
    );

    assert!(reduction.state_changed);
    assert_eq!(state.session.generation, 1);
    assert_eq!(
        state.session.selected_session_id.as_deref(),
        Some("session-2")
    );
    assert_eq!(reduction.effects.len(), 2);
    assert!(matches!(
        &reduction.effects[0].kind,
        EffectKind::CancelScope { cancelled_scope } if cancelled_scope == &old_scope
    ));
    assert!(matches!(
        &reduction.effects[1].kind,
        EffectKind::LoadSession { session_id } if session_id == "session-2"
    ));
    assert!(reduction.effects[0].id < reduction.effects[1].id);
    assert_eq!(reduction.effects[0].scope, state.effect_scope());
    assert_eq!(reduction.effects[1].scope, state.effect_scope());
    assert!(state.validate().is_ok());
}

#[test]
fn composer_replace_and_clear_keep_cursor_valid() {
    let mut state = AppState::default();

    let replaced = reduce(
        &mut state,
        Action::Composer(ComposerAction::ReplaceBuffer("你好".to_owned())),
    );
    assert!(replaced.state_changed);
    assert_eq!(state.composer.buffer, "你好");
    assert_eq!(state.composer.cursor, "你好".len());
    assert!(state.validate().is_ok());

    let cleared = reduce(&mut state, Action::Composer(ComposerAction::Clear));
    assert!(cleared.state_changed);
    assert_eq!(state.composer.buffer, "");
    assert_eq!(state.composer.cursor, 0);
    assert!(state.validate().is_ok());
}

#[test]
fn typed_service_action_updates_connection_projection() {
    let mut state = AppState::default();

    let reduction = reduce(
        &mut state,
        Action::Service(ServiceAction::ConnectionChanged(ConnectionState::Connected)),
    );

    assert!(reduction.state_changed);
    assert_eq!(state.connection, ConnectionState::Connected);
    assert!(reduction.effects.is_empty());
}

#[test]
fn selecting_current_session_again_is_an_exact_noop() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let before = state.clone();

    let reduction = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );

    assert!(!reduction.state_changed);
    assert!(reduction.effects.is_empty());
    assert_eq!(state, before);
}
