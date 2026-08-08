use zen_agent_tui_app::app::{
    reduce, Action, AppNoticeCode, AppState, ComposerAction, ConnectionState, FocusTarget,
    NavigationAction, OverlayKind, ServiceAction, SessionAction, SubmissionState,
};
use zen_agent_tui_app::effect::{
    EffectCompletion, EffectFailureCode, EffectId, EffectKind, EffectResult,
};

fn state_with_selected_session() -> AppState {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    state
}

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

#[test]
fn submit_moves_buffer_to_pending_projection_and_emits_exact_effect() {
    let mut state = state_with_selected_session();
    reduce(
        &mut state,
        Action::Composer(ComposerAction::ReplaceBuffer("hello".to_owned())),
    );

    let reduction = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit {
            skills: vec!["skill.safe".to_owned()],
        }),
    );

    assert!(reduction.state_changed);
    assert_eq!(reduction.effects.len(), 1);
    let effect = &reduction.effects[0];
    assert!(matches!(
        &effect.kind,
        EffectKind::SubmitPrompt { session_id, text, skills }
            if session_id == "session-1"
                && text == "hello"
                && skills.len() == 1
                && skills[0] == "skill.safe"
    ));
    assert_eq!(state.composer.buffer, "");
    assert_eq!(
        state.composer.submission,
        SubmissionState::Pending {
            effect_id: effect.id
        }
    );
    assert_eq!(
        state
            .conversation
            .pending_user
            .as_ref()
            .map(|pending| pending.text.as_str()),
        Some("hello")
    );
    assert!(state.validate().is_ok());
}

#[test]
fn matching_submit_reconcile_clears_pending_posture() {
    let mut state = state_with_selected_session();
    state.composer.buffer = "hello".to_owned();
    state.composer.cursor = 5;
    let submitted = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );
    let effect = submitted.effects[0].clone();

    let reduction = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: effect.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
            },
        }),
    );

    assert!(reduction.state_changed);
    assert_eq!(state.composer.submission, SubmissionState::Idle);
    assert_eq!(state.conversation.pending_user, None);
    assert!(state.validate().is_ok());
}

#[test]
fn matching_submit_failure_restores_draft_and_emits_typed_notice() {
    let mut state = state_with_selected_session();
    state.composer.buffer = "retry me".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let submitted = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );
    let effect = submitted.effects[0].clone();

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: effect.scope,
            result: EffectResult::Failed(EffectFailureCode::SubmitFailed),
        }),
    );

    assert_eq!(state.composer.buffer, "retry me");
    assert_eq!(state.composer.cursor, "retry me".len());
    assert_eq!(state.composer.submission, SubmissionState::Idle);
    assert_eq!(state.conversation.pending_user, None);
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::SubmitFailed)
    );
    assert!(state.validate().is_ok());
}

#[test]
fn wrong_identity_submit_completion_cannot_clear_pending_state() {
    let mut state = state_with_selected_session();
    state.composer.buffer = "hello".to_owned();
    state.composer.cursor = 5;
    let submitted = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );
    let effect = submitted.effects[0].clone();
    let before = state.clone();

    let reduction = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: EffectId(effect.id.0 + 1000),
            scope: effect.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
            },
        }),
    );

    assert_eq!(state, before);
    assert!(!reduction.state_changed);
}
