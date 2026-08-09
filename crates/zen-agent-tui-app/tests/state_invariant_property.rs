use zen_agent_tui_app::app::{
    reduce, Action, AppNotice, AppNoticeCode, AppState, ComposerAction, DirtyRegions, FocusTarget,
    NavigationAction, NotificationQueue, Overlay, OverlayKind, PendingUserProjection,
    ProjectedServiceBatch, RecoveryState, Route, ServiceAction, SessionAction, SessionSummary,
    StateInvariantError, SubmissionState, NOTIFICATION_CAPACITY,
};
use zen_agent_tui_app::effect::EffectId;

#[derive(Debug, Clone, Copy)]
enum Operation {
    FocusNext,
    FocusPrevious,
    OpenHelp,
    CloseOverlay,
    ReplaceBuffer,
    Submit,
    SelectFirst,
    SelectSecond,
    InsertText,
    Backspace,
    MoveNext,
    Activate,
    Escape,
    OpenSessions,
    OpenContext,
    InterruptOrClear,
}

fn apply(state: &mut AppState, operation: Operation) {
    let action = match operation {
        Operation::FocusNext => Action::Navigation(NavigationAction::FocusNext),
        Operation::FocusPrevious => Action::Navigation(NavigationAction::FocusPrevious),
        Operation::OpenHelp => Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Help)),
        Operation::CloseOverlay => Action::Navigation(NavigationAction::CloseOverlay),
        Operation::ReplaceBuffer => {
            Action::Composer(ComposerAction::ReplaceBuffer("hello".to_owned()))
        }
        Operation::Submit => Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
        Operation::SelectFirst => Action::Session(SessionAction::Select("session-1".to_owned())),
        Operation::SelectSecond => Action::Session(SessionAction::Select("session-2".to_owned())),
        Operation::InsertText => Action::Composer(ComposerAction::InsertText("好".to_owned())),
        Operation::Backspace => Action::Composer(ComposerAction::Backspace),
        Operation::MoveNext => Action::Navigation(NavigationAction::MoveNext),
        Operation::Activate => Action::Navigation(NavigationAction::Activate),
        Operation::Escape => Action::Navigation(NavigationAction::Escape),
        Operation::OpenSessions => {
            Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Sessions))
        }
        Operation::OpenContext => {
            Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Context))
        }
        Operation::InterruptOrClear => Action::Navigation(NavigationAction::InterruptOrClear),
    };
    reduce(state, action);
}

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

#[test]
fn resyncing_requires_a_selected_session() {
    let mut state = AppState::default();
    state.session.recovery = RecoveryState::Resyncing;

    assert_eq!(
        state.validate(),
        Err(StateInvariantError::ResyncingWithoutSelectedSession)
    );
}

#[test]
fn applied_batches_never_reduce_the_sequence_cursor() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    state.conversation.applied_sequence = 9;
    let before = state.clone();

    let reduction = reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(ProjectedServiceBatch {
            scope: before.effect_scope(),
            session_id: "session-1".to_owned(),
            through_sequence: 8,
            conversation: Vec::new(),
            stream_postures: Vec::new(),
            task: None,
            tool: None,
            approval: None,
            error: None,
        })),
    );

    assert_eq!(state, before);
    assert!(!reduction.state_changed);
    assert!(reduction.effects.is_empty());
}

#[test]
fn every_four_action_sequence_preserves_state_invariants() {
    const OPS: [Operation; 16] = [
        Operation::FocusNext,
        Operation::FocusPrevious,
        Operation::OpenHelp,
        Operation::CloseOverlay,
        Operation::ReplaceBuffer,
        Operation::Submit,
        Operation::SelectFirst,
        Operation::SelectSecond,
        Operation::InsertText,
        Operation::Backspace,
        Operation::MoveNext,
        Operation::Activate,
        Operation::Escape,
        Operation::OpenSessions,
        Operation::OpenContext,
        Operation::InterruptOrClear,
    ];

    for first in OPS {
        for second in OPS {
            for third in OPS {
                for fourth in OPS {
                    let mut state = AppState::default();
                    for operation in [first, second, third, fourth] {
                        apply(&mut state, operation);
                        assert!(
                            state.validate().is_ok(),
                            "invalid after sequence: {first:?}, {second:?}, {third:?}, {fourth:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn non_empty_session_summaries_require_an_in_bounds_highlight() {
    let mut state = AppState::default();
    state.session.summaries = vec![SessionSummary {
        session_id: "session-1".to_owned(),
        title: "one".to_owned(),
    }];

    assert_eq!(
        state.validate(),
        Err(StateInvariantError::SessionHighlightMissing)
    );
    state.session.highlighted_index = Some(1);
    assert_eq!(
        state.validate(),
        Err(StateInvariantError::SessionHighlightOutOfBounds)
    );
}

#[test]
fn interrupt_posture_requires_a_pending_submission() {
    let mut state = AppState::default();
    state.composer.interrupt_pending = true;

    assert_eq!(
        state.validate(),
        Err(StateInvariantError::InterruptWithoutPendingSubmission)
    );
}

#[test]
fn session_generation_is_monotonic_across_distinct_switches() {
    let mut state = AppState::default();
    let mut observed = Vec::new();
    for session_id in ["session-1", "session-2", "session-1", "session-3"] {
        reduce(
            &mut state,
            Action::Session(SessionAction::Select(session_id.to_owned())),
        );
        observed.push(state.session.generation);
    }
    assert_eq!(observed, vec![1, 2, 3, 4]);
}
