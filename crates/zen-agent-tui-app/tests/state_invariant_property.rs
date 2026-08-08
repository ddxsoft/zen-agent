use zen_agent_tui_app::app::{
    AppNotice, AppNoticeCode, AppState, DirtyRegions, FocusTarget, NotificationQueue, Overlay,
    OverlayKind, PendingUserProjection, Route, StateInvariantError, SubmissionState,
    NOTIFICATION_CAPACITY,
};
use zen_agent_tui_app::effect::EffectId;

#[test]
fn default_state_is_chat_focused_on_composer_and_valid() {
    let state = AppState::default();

    assert_eq!(state.route, Route::Chat);
    assert_eq!(state.focus, FocusTarget::Composer);
    assert_eq!(state.overlay, None);
    assert_eq!(state.session.generation, 0);
    assert_eq!(state.session.selected_session_id, None);
    assert!(state.validate().is_ok());
}

#[test]
fn overlay_remembers_the_focus_it_must_restore() {
    let overlay = Overlay::new(OverlayKind::Help, FocusTarget::Conversation);

    assert_eq!(overlay.kind, OverlayKind::Help);
    assert_eq!(overlay.return_focus, FocusTarget::Conversation);
}

#[test]
fn composer_cursor_must_be_on_a_utf8_boundary() {
    let mut state = AppState::default();
    state.composer.buffer = "é".to_owned();
    state.composer.cursor = 1;

    assert_eq!(
        state.validate(),
        Err(StateInvariantError::ComposerCursorOutOfBounds)
    );
}

#[test]
fn focus_traversal_wraps_in_both_directions() {
    assert_eq!(FocusTarget::Sessions.next(), FocusTarget::Conversation);
    assert_eq!(FocusTarget::Conversation.next(), FocusTarget::Context);
    assert_eq!(FocusTarget::Context.next(), FocusTarget::Composer);
    assert_eq!(FocusTarget::Composer.next(), FocusTarget::Sessions);

    assert_eq!(FocusTarget::Sessions.previous(), FocusTarget::Composer);
    assert_eq!(FocusTarget::Composer.previous(), FocusTarget::Context);
    assert_eq!(FocusTarget::Context.previous(), FocusTarget::Conversation);
    assert_eq!(FocusTarget::Conversation.previous(), FocusTarget::Sessions);
}

#[test]
fn notification_queue_keeps_only_its_bounded_recent_window() {
    let mut notifications = NotificationQueue::default();
    assert!(notifications.is_empty());

    for _ in 0..NOTIFICATION_CAPACITY {
        notifications.push(AppNotice {
            code: AppNoticeCode::InvalidAction,
        });
    }
    notifications.push(AppNotice {
        code: AppNoticeCode::SubmitFailed,
    });

    assert_eq!(notifications.len(), NOTIFICATION_CAPACITY);
    assert_eq!(
        notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::SubmitFailed)
    );
}

#[test]
fn dirty_region_constants_cover_none_and_all() {
    assert_eq!(
        DirtyRegions::NONE,
        DirtyRegions {
            header: false,
            sessions: false,
            conversation: false,
            context: false,
            composer: false,
            status_bar: false,
            overlay: false,
        }
    );
    assert_eq!(
        DirtyRegions::ALL,
        DirtyRegions {
            header: true,
            sessions: true,
            conversation: true,
            context: true,
            composer: true,
            status_bar: true,
            overlay: true,
        }
    );
}

#[test]
fn pending_projection_and_submission_identity_must_match() {
    let mut state = AppState::default();
    state.session.selected_session_id = Some("session-1".to_owned());
    state.conversation.pending_user = Some(PendingUserProjection {
        effect_id: EffectId(41),
        scope: state.effect_scope(),
        text: "hello".to_owned(),
    });
    state.composer.submission = SubmissionState::Pending {
        effect_id: EffectId(42),
    };

    assert_eq!(
        state.validate(),
        Err(StateInvariantError::PendingSubmissionMismatch)
    );
}
