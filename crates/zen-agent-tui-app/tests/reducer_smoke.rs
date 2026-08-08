use zen_agent_presentation::{
    BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity, StreamKey,
};
use zen_agent_tui_app::app::{
    reduce, Action, AppNoticeCode, AppState, ComposerAction, ConnectionState, ConversationBlock,
    FocusTarget, NavigationAction, OverlayKind, ProjectedServiceBatch, RecoveryState,
    ServiceAction, SessionAction, SubmissionState, SubmitDisposition, WatchMode,
};
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectFailureCode, EffectId, EffectKind, EffectResult, EffectScope,
};

fn state_with_selected_session() -> AppState {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    state
}

fn selected_state_at_sequence(sequence: u64) -> (AppState, EffectScope) {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    state.conversation.applied_sequence = sequence;
    let scope = state.effect_scope();
    (state, scope)
}

fn assistant_block(id: &str, sequence: u64, text: &str) -> MessageBlock {
    MessageBlock {
        meta: BlockMeta {
            id: BlockId(id.to_owned()),
            revision: sequence,
            stream_key: Some(StreamKey(id.to_owned())),
            sequence_no: Some(sequence),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::NeverCollapse,
        },
        text: text.to_owned(),
    }
}

fn pending_submit_state() -> (AppState, Effect) {
    let (mut state, _) = selected_state_at_sequence(0);
    state.composer.buffer = "hello".to_owned();
    state.composer.cursor = 5;
    let reduction = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );
    (state, reduction.effects[0].clone())
}

#[test]
fn bootstrap_emits_connect_and_list_without_selecting_a_session() {
    let mut state = AppState::default();
    let reduction = reduce(
        &mut state,
        Action::Bootstrap {
            watch_mode: WatchMode::Stream,
        },
    );

    assert_eq!(state.connection, ConnectionState::Connecting);
    assert_eq!(state.session.selected_session_id, None);
    assert_eq!(reduction.effects.len(), 2);
    assert!(matches!(reduction.effects[0].kind, EffectKind::Connect));
    assert!(matches!(
        reduction.effects[1].kind,
        EffectKind::ListSessions
    ));

    let before = state.clone();
    let second = reduce(
        &mut state,
        Action::Bootstrap {
            watch_mode: WatchMode::Poll,
        },
    );
    assert_eq!(state, before);
    assert!(!second.state_changed);
    assert!(second.effects.is_empty());
}

#[test]
fn contiguous_projected_batches_advance_and_upsert_by_block_id() {
    let (mut state, scope) = selected_state_at_sequence(4);
    let first = assistant_block("stream-1", 5, "hel");
    let reduction = reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(ProjectedServiceBatch {
            scope: scope.clone(),
            session_id: "session-1".to_owned(),
            through_sequence: 5,
            conversation: vec![ConversationBlock::Assistant(first)],
            task: None,
            tool: None,
            approval: None,
        })),
    );

    assert!(reduction.state_changed);
    assert_eq!(state.conversation.applied_sequence, 5);
    assert_eq!(state.conversation.blocks.len(), 1);

    let updated = assistant_block("stream-1", 6, "hello");
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(ProjectedServiceBatch {
            scope,
            session_id: "session-1".to_owned(),
            through_sequence: 6,
            conversation: vec![ConversationBlock::Assistant(updated.clone())],
            task: None,
            tool: None,
            approval: None,
        })),
    );
    assert_eq!(state.conversation.applied_sequence, 6);
    assert_eq!(state.conversation.blocks.len(), 1);
    assert_eq!(
        state.conversation.blocks[0],
        ConversationBlock::Assistant(updated)
    );
}

#[test]
fn wrong_scope_or_session_projected_batch_is_an_exact_noop() {
    let (mut state, scope) = selected_state_at_sequence(4);
    let cases = [
        ProjectedServiceBatch {
            scope: EffectScope::root(),
            session_id: "session-1".to_owned(),
            through_sequence: 5,
            conversation: vec![ConversationBlock::Assistant(assistant_block(
                "wrong-scope",
                5,
                "ignored",
            ))],
            task: None,
            tool: None,
            approval: None,
        },
        ProjectedServiceBatch {
            scope,
            session_id: "session-2".to_owned(),
            through_sequence: 5,
            conversation: vec![ConversationBlock::Assistant(assistant_block(
                "wrong-session",
                5,
                "ignored",
            ))],
            task: None,
            tool: None,
            approval: None,
        },
    ];

    for batch in cases {
        let before = state.clone();
        let reduction = reduce(
            &mut state,
            Action::Service(ServiceAction::EventsApplied(batch)),
        );
        assert_eq!(state, before);
        assert!(!reduction.state_changed);
        assert!(reduction.effects.is_empty());
    }
}

#[test]
fn matching_gap_pauses_watch_and_emits_exactly_one_resync() {
    let (mut state, scope) = selected_state_at_sequence(4);
    let first = reduce(
        &mut state,
        Action::Service(ServiceAction::SequenceGap {
            scope: scope.clone(),
            session_id: "session-1".to_owned(),
            expected: 5,
            observed: 8,
        }),
    );
    let second = reduce(
        &mut state,
        Action::Service(ServiceAction::SequenceGap {
            scope,
            session_id: "session-1".to_owned(),
            expected: 5,
            observed: 9,
        }),
    );

    assert_eq!(state.session.recovery, RecoveryState::Resyncing);
    assert_eq!(state.connection, ConnectionState::Degraded);
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::SequenceGap)
    );
    assert_eq!(first.effects.len(), 1);
    assert!(matches!(
        &first.effects[0].kind,
        EffectKind::ResyncSession { session_id } if session_id == "session-1"
    ));
    assert!(!second.state_changed);
    assert!(second.effects.is_empty());
}

#[test]
fn resync_replaces_service_truth_and_restarts_watch_from_exact_cursor() {
    let (mut state, scope) = selected_state_at_sequence(4);
    state.conversation.blocks = vec![ConversationBlock::Assistant(assistant_block(
        "old", 4, "stale",
    ))];
    let gap = reduce(
        &mut state,
        Action::Service(ServiceAction::SequenceGap {
            scope,
            session_id: "session-1".to_owned(),
            expected: 5,
            observed: 8,
        }),
    );
    let resync = gap.effects[0].clone();
    let replacement = ConversationBlock::Assistant(assistant_block("new", 8, "truth"));

    let completed = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: resync.id,
            scope: resync.scope,
            result: EffectResult::SessionResynced {
                session_id: "session-1".to_owned(),
                blocks: vec![replacement.clone()],
                applied_sequence: 8,
            },
        }),
    );

    assert_eq!(state.conversation.blocks, vec![replacement]);
    assert_eq!(state.conversation.applied_sequence, 8);
    assert_eq!(state.session.recovery, RecoveryState::Watching);
    assert_eq!(completed.effects.len(), 1);
    assert!(matches!(
        &completed.effects[0].kind,
        EffectKind::WatchEvents { session_id, after_sequence }
            if session_id == "session-1" && *after_sequence == 8
    ));
}

#[test]
fn poll_degradation_emits_one_reconnect_and_reconnected_restarts_watch() {
    let (mut state, scope) = selected_state_at_sequence(11);
    let degraded = reduce(
        &mut state,
        Action::Service(ServiceAction::WatchModeChanged {
            scope: scope.clone(),
            mode: WatchMode::Poll,
        }),
    );

    assert_eq!(state.session.watch_mode, WatchMode::Poll);
    assert_eq!(state.session.reconnect_attempt, Some(1));
    assert_eq!(state.connection, ConnectionState::Degraded);
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::WatchDegraded)
    );
    assert_eq!(degraded.effects.len(), 1);
    assert!(matches!(
        &degraded.effects[0].kind,
        EffectKind::Reconnect { session_id, after_sequence, attempt }
            if session_id == "session-1" && *after_sequence == 11 && *attempt == 1
    ));

    let before_repeat = state.clone();
    let repeated = reduce(
        &mut state,
        Action::Service(ServiceAction::WatchModeChanged {
            scope,
            mode: WatchMode::Poll,
        }),
    );
    assert_eq!(state, before_repeat);
    assert!(!repeated.state_changed);

    let reconnect = degraded.effects[0].clone();
    let completed = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: reconnect.id,
            scope: reconnect.scope,
            result: EffectResult::Reconnected {
                session_id: "session-1".to_owned(),
                after_sequence: 11,
            },
        }),
    );
    assert_eq!(state.session.reconnect_attempt, None);
    assert_eq!(state.connection, ConnectionState::Connected);
    assert!(matches!(
        &completed.effects[0].kind,
        EffectKind::WatchEvents { session_id, after_sequence }
            if session_id == "session-1" && *after_sequence == 11
    ));
}

#[test]
fn session_switch_resets_watch_and_recovery_posture() {
    let mut state = state_with_selected_session();
    state.session.watch_mode = WatchMode::Poll;
    state.session.recovery = RecoveryState::Resyncing;
    state.session.reconnect_attempt = Some(3);

    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-2".to_owned())),
    );

    assert_eq!(state.session.watch_mode, WatchMode::Stream);
    assert_eq!(state.session.recovery, RecoveryState::Watching);
    assert_eq!(state.session.reconnect_attempt, None);
}

#[test]
fn waiting_approval_reconcile_clears_pending_and_uses_safe_notice() {
    let (mut state, submit) = pending_submit_state();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 7,
                disposition: SubmitDisposition::WaitingApproval,
            },
        }),
    );

    assert_eq!(state.composer.submission, SubmissionState::Idle);
    assert_eq!(state.conversation.pending_user, None);
    assert_eq!(state.conversation.applied_sequence, 7);
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::ApprovalRequiresLegacy)
    );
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
                applied_sequence: 0,
                disposition: SubmitDisposition::Completed,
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
                applied_sequence: 0,
                disposition: SubmitDisposition::Completed,
            },
        }),
    );

    assert_eq!(state, before);
    assert!(!reduction.state_changed);
}
