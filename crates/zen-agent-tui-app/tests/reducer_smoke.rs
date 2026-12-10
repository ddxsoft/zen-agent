use zen_agent_presentation::{
    BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity, StreamKey, TaskStatusBlock,
    ToolCallBlock, ToolResultBlock,
};
use zen_agent_tui_app::app::{
    merge_reconciled_blocks, reduce, Action, AppNoticeCode, AppState, ComposerAction,
    ConnectionState, ConversationBlock, FocusTarget, NavigationAction, OverlayKind,
    ProjectedServiceBatch, RecoveryState, Reduction, ServiceAction, SessionAction,
    SessionCreationState, SessionSummary, SubmissionState, SubmitDisposition, TerminalAction,
    WatchMode,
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

fn state_with_loaded_session() -> AppState {
    let mut state = AppState::default();
    let selection = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selection
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("select emits load");
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: None,
            },
        }),
    );
    state
}

fn loaded_state_and_watch_effect() -> (AppState, Effect) {
    let mut state = AppState::default();
    let selection = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selection
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("select emits load");
    let loaded = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: None,
            },
        }),
    );
    let watch = loaded
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::WatchEvents { .. }))
        .expect("load emits watch");
    (state, watch)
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
    let mut state = state_with_loaded_session();
    state.conversation.applied_sequence = 0;
    state.composer.buffer = "hello".to_owned();
    state.composer.cursor = 5;
    let reduction = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );
    (state, reduction.effects[0].clone())
}

fn user_block(id: &str, sequence: u64, text: &str) -> MessageBlock {
    MessageBlock {
        meta: BlockMeta {
            id: BlockId(id.to_owned()),
            revision: sequence,
            stream_key: None,
            sequence_no: Some(sequence),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::NeverCollapse,
        },
        text: text.to_owned(),
    }
}

fn tool_result_block(id: &str, revision: u64, text: &str) -> ToolResultBlock {
    ToolResultBlock {
        meta: BlockMeta {
            id: BlockId(id.to_owned()),
            revision,
            stream_key: None,
            sequence_no: Some(revision),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Collapsed,
        },
        text: text.to_owned(),
        truncated: false,
        original_bytes: text.len(),
    }
}

fn conversation_safe_texts(state: &AppState) -> Vec<&str> {
    state
        .conversation
        .scrollback
        .store
        .blocks()
        .iter()
        .map(ConversationBlock::safe_text)
        .collect()
}

fn submit_first_confirmed_user(state: &mut AppState, text: &str) -> (Effect, Reduction) {
    state.session.selected_session_id = Some("session-1".to_owned());
    state.composer.buffer = text.to_owned();
    state.composer.cursor = text.len();
    let submit = reduce(
        state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects
    .into_iter()
    .find(|effect| matches!(effect.kind, EffectKind::SubmitPrompt { .. }))
    .expect("submit effect");
    let reconciliation = reduce(
        state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope: submit.scope.clone(),
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: vec![ConversationBlock::User(user_block("user-1", 1, text))],
                applied_sequence: 1,
                disposition: SubmitDisposition::Completed,
                pending_approval: None,
            },
        }),
    );
    (submit, reconciliation)
}

#[test]
fn first_confirmed_user_submit_issues_one_root_list_refresh() {
    let mut state = AppState::default();
    let (_, reconciliation) = submit_first_confirmed_user(&mut state, "first prompt");

    let refreshes = reconciliation
        .effects
        .iter()
        .filter(|effect| matches!(effect.kind, EffectKind::ListSessions))
        .collect::<Vec<_>>();
    assert_eq!(refreshes.len(), 1);
    assert_eq!(refreshes[0].scope, EffectScope::root());
}

#[test]
fn later_confirmed_user_submit_does_not_refresh_title_again() {
    let mut state = AppState::default();
    let (_, first) = submit_first_confirmed_user(&mut state, "first prompt");
    let refresh = first
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::ListSessions))
        .expect("first submit refreshes sessions");
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: refresh.id,
            scope: refresh.scope,
            result: EffectResult::SessionsListed(Vec::new()),
        }),
    );
    state.composer.buffer = "second prompt".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let submit = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects
    .into_iter()
    .find(|effect| matches!(effect.kind, EffectKind::SubmitPrompt { .. }))
    .expect("second submit effect");
    let reconciliation = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: vec![
                    ConversationBlock::User(user_block("user-1", 1, "first prompt")),
                    ConversationBlock::User(user_block("user-2", 2, "second prompt")),
                ],
                applied_sequence: 2,
                disposition: SubmitDisposition::Completed,
                pending_approval: None,
            },
        }),
    );

    assert!(reconciliation
        .effects
        .iter()
        .all(|effect| !matches!(effect.kind, EffectKind::ListSessions)));
}

#[test]
fn superseded_root_session_list_cannot_overwrite_newer_summaries() {
    let mut state = AppState::default();
    let original = reduce(
        &mut state,
        Action::Bootstrap {
            watch_mode: WatchMode::Stream,
        },
    )
    .effects
    .into_iter()
    .find(|effect| matches!(effect.kind, EffectKind::ListSessions))
    .expect("bootstrap list effect");
    let (_, reconciliation) = submit_first_confirmed_user(&mut state, "first prompt");
    let refresh = reconciliation
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::ListSessions))
        .expect("title refresh effect");

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: refresh.id,
            scope: refresh.scope,
            result: EffectResult::SessionsListed(vec![SessionSummary {
                session_id: "new".to_owned(),
                title: "new".to_owned(),
            }]),
        }),
    );
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: original.id,
            scope: original.scope,
            result: EffectResult::SessionsListed(vec![SessionSummary {
                session_id: "old".to_owned(),
                title: "old".to_owned(),
            }]),
        }),
    );

    assert_eq!(state.session.summaries[0].session_id, "new");
}

#[test]
fn connect_completion_marks_connected_after_bootstrap_then_select() {
    let mut state = AppState::default();
    let bootstrap = reduce(
        &mut state,
        Action::Bootstrap {
            watch_mode: WatchMode::Stream,
        },
    );
    let connect = bootstrap
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::Connect))
        .expect("bootstrap emits connect");

    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    assert_eq!(state.connection, ConnectionState::Connecting);
    assert_eq!(
        state.session.selected_session_id.as_deref(),
        Some("session-1")
    );

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: connect.id,
            scope: connect.scope,
            result: EffectResult::Connected,
        }),
    );

    assert_eq!(state.connection, ConnectionState::Connected);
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
            stream_postures: Vec::new(),
            task: None,
            tool: None,
            approval: None,
            error: None,
            execution_todo: None,
            approval_event: None,
        })),
    );

    assert!(reduction.state_changed);
    assert_eq!(state.conversation.applied_sequence, 5);
    assert_eq!(state.conversation.scrollback.store.blocks().len(), 1);

    let updated = assistant_block("stream-1", 6, "hello");
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(ProjectedServiceBatch {
            scope,
            session_id: "session-1".to_owned(),
            through_sequence: 6,
            conversation: vec![ConversationBlock::Assistant(updated.clone())],
            stream_postures: Vec::new(),
            task: None,
            tool: None,
            approval: None,
            error: None,
            execution_todo: None,
            approval_event: None,
        })),
    );
    assert_eq!(state.conversation.applied_sequence, 6);
    assert_eq!(state.conversation.scrollback.store.blocks().len(), 1);
    assert_eq!(
        state.conversation.scrollback.store.blocks()[0],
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
            stream_postures: Vec::new(),
            task: None,
            tool: None,
            approval: None,
            error: None,
            execution_todo: None,
            approval_event: None,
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
            stream_postures: Vec::new(),
            task: None,
            tool: None,
            approval: None,
            error: None,
            execution_todo: None,
            approval_event: None,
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
fn checklist_projection_keeps_the_latest_revision_for_the_selected_session() {
    use zen_agent_client::snapshots::{ExecutionTodoSnapshot, RuntimeEventSnapshot};
    use zen_agent_tui_app::runtime::{classify_safe_runtime_event, ScopedServiceBatch, SequenceOutcome, SequenceProcessor};

    let (mut state, watch) = loaded_state_and_watch_effect();
    let mut sequence = SequenceProcessor::new(watch.scope.clone(), 0);
    for (sequence_no, revision, session_id) in [(1, 8, "session-1"), (2, 2, "session-1"), (3, 99, "other")] {
        let event = RuntimeEventSnapshot {
            session_id: session_id.to_owned(), sequence_no,
            event_type: "ExecutionTodoChanged".to_owned(),
            payload_json: format!(r#"{{"revision":{revision},"items":[]}}"#),
            recorded_at: String::new(), requested_after_sequence_no: 0,
            latest_sequence_no: sequence_no, replay_kind: String::new(), stream_terminal: false,
        };
        let outcome = sequence.push(ScopedServiceBatch {
            effect_id: watch.id, scope: watch.scope.clone(), session_id: "session-1".to_owned(),
            effective_mode: WatchMode::Stream, notice_code: None,
            events: vec![classify_safe_runtime_event(&event)],
        });
        if session_id == "other" {
            assert_eq!(outcome, SequenceOutcome::Stale);
        } else {
            let SequenceOutcome::Applied(batch) = outcome else { panic!("event should advance the stream cursor"); };
            reduce(&mut state, Action::Service(ServiceAction::EventsApplied(batch)));
        }
        assert_eq!(state.context.execution_todo, Some(ExecutionTodoSnapshot { revision: 8, items: Vec::new() }));
    }
    reduce(&mut state, Action::Session(SessionAction::Select("session-2".into())));
    assert!(state.context.execution_todo.is_none());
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
    state
        .conversation
        .scrollback
        .replace_all(vec![ConversationBlock::Assistant(assistant_block(
            "old", 4, "stale",
        ))]);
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

    assert_eq!(state.conversation.scrollback.store.blocks(), &[replacement]);
    assert_eq!(state.conversation.applied_sequence, 8);
    assert_eq!(state.session.recovery, RecoveryState::Watching);
    assert!(completed.effects.iter().any(|effect| matches!(
        &effect.kind,
        EffectKind::WatchEvents { session_id, after_sequence }
            if session_id == "session-1" && *after_sequence == 8
    )));
    assert!(completed.effects.iter().any(|effect| matches!(&effect.kind, EffectKind::LoadExecutionTodo { session_id } if session_id == "session-1")));
}

#[test]
fn resync_snapshot_preserves_upscrolled_viewport_and_terminal_resize_reflows() {
    let (mut state, scope) = selected_state_at_sequence(4);
    let resized = reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 70,
            height: 12,
        }),
    );
    assert!(resized.state_changed);
    assert!(state.conversation.scrollback.layout.width > 0);

    state.conversation.scrollback.replace_all(
        (0..20)
            .map(|index| {
                ConversationBlock::Assistant(assistant_block(&format!("block-{index}"), 1, "text"))
            })
            .collect(),
    );
    state.conversation.scrollback.scroll_by_rows(3);
    let before = state
        .conversation
        .scrollback
        .viewport
        .anchor()
        .cloned()
        .expect("upscrolled anchor");
    assert!(!state.conversation.scrollback.viewport.follow());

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
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: resync.id,
            scope: resync.scope,
            result: EffectResult::SessionResynced {
                session_id: "session-1".to_owned(),
                blocks: (0..20)
                    .map(|index| {
                        ConversationBlock::Assistant(assistant_block(
                            &format!("block-{index}"),
                            2,
                            "updated",
                        ))
                    })
                    .collect(),
                applied_sequence: 8,
            },
        }),
    );

    assert!(!state.conversation.scrollback.viewport.follow());
    let after = state.conversation.scrollback.viewport.anchor().unwrap();
    assert_eq!(after.segment_id.block_id, before.segment_id.block_id);
    assert_eq!(after.source_byte_offset, before.source_byte_offset);
}

#[test]
fn poll_degradation_emits_one_reconnect_and_reconnected_starts_resync() {
    let (mut state, scope) = selected_state_at_sequence(11);
    let degraded = reduce(
        &mut state,
        Action::Service(ServiceAction::WatchModeChanged {
            scope: scope.clone(),
            mode: WatchMode::Poll,
        }),
    );

    assert_eq!(state.session.watch_mode, WatchMode::Poll);
    assert_eq!(
        state.session.recovery,
        RecoveryState::Reconnecting { attempt: 1 }
    );
    assert_eq!(
        state.connection,
        ConnectionState::Reconnecting { attempt: 1 }
    );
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
    assert_eq!(state.session.recovery, RecoveryState::Resyncing);
    assert_eq!(state.connection, ConnectionState::Connected);
    assert!(matches!(
        &completed.effects[0].kind,
        EffectKind::ResyncSession { session_id } if session_id == "session-1"
    ));
}

#[test]
fn watch_failure_starts_bounded_reconnect_attempt_one() {
    let (mut state, watch) = loaded_state_and_watch_effect();

    let reduction = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: watch.id,
            scope: watch.scope,
            result: EffectResult::WatchFailed {
                session_id: "session-1".to_owned(),
            },
        }),
    );

    assert_eq!(
        state.session.recovery,
        RecoveryState::Reconnecting { attempt: 1 }
    );
    assert_eq!(
        state.connection,
        ConnectionState::Reconnecting { attempt: 1 }
    );
    assert!(matches!(
        reduction.effects.as_slice(),
        [Effect {
            kind: EffectKind::Reconnect { attempt: 1, .. },
            ..
        }]
    ));
}

#[test]
fn fifth_reconnect_failure_exhausts_and_restores_pending_message() {
    let (mut state, watch) = loaded_state_and_watch_effect();
    state.composer.buffer = "keep me".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );

    let mut reduction = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: watch.id,
            scope: watch.scope,
            result: EffectResult::WatchFailed {
                session_id: "session-1".to_owned(),
            },
        }),
    );
    for attempt in 1..=5 {
        let reconnect = reduction
            .effects
            .into_iter()
            .find(|effect| matches!(effect.kind, EffectKind::Reconnect { .. }))
            .expect("attempt below the limit emits reconnect");
        reduction = reduce(
            &mut state,
            Action::EffectCompleted(EffectCompletion {
                id: reconnect.id,
                scope: reconnect.scope,
                result: EffectResult::ReconnectFailed {
                    session_id: "session-1".to_owned(),
                    attempt,
                },
            }),
        );
    }

    assert_eq!(state.session.recovery, RecoveryState::Exhausted);
    assert_eq!(state.composer.buffer, "keep me");
    assert_eq!(state.composer.submission, SubmissionState::Idle);
    assert_eq!(state.conversation.pending_user, None);
    assert!(!reduction
        .effects
        .iter()
        .any(|effect| matches!(effect.kind, EffectKind::Reconnect { .. })));
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::ReconnectExhausted)
    );
}

#[test]
fn reconnected_resyncs_before_restarting_watch() {
    let (mut state, watch) = loaded_state_and_watch_effect();
    let reconnect = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: watch.id,
            scope: watch.scope,
            result: EffectResult::WatchFailed {
                session_id: "session-1".to_owned(),
            },
        }),
    )
    .effects
    .remove(0);

    let reduction = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: reconnect.id,
            scope: reconnect.scope,
            result: EffectResult::Reconnected {
                session_id: "session-1".to_owned(),
                after_sequence: 0,
            },
        }),
    );

    assert_eq!(state.session.recovery, RecoveryState::Resyncing);
    assert!(matches!(
        reduction.effects.as_slice(),
        [Effect {
            kind: EffectKind::ResyncSession { .. },
            ..
        }]
    ));
}

#[test]
fn reconnect_slash_restarts_attempt_one_after_exhaustion() {
    let mut state = state_with_loaded_session();
    state.session.recovery = RecoveryState::Exhausted;
    state.connection = ConnectionState::Degraded;
    state.composer.buffer = "/reconnect".to_owned();
    state.composer.cursor = state.composer.buffer.len();

    let reduction = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );

    assert_eq!(
        state.session.recovery,
        RecoveryState::Reconnecting { attempt: 1 }
    );
    assert!(matches!(
        reduction.effects.as_slice(),
        [Effect {
            kind: EffectKind::Reconnect { attempt: 1, .. },
            ..
        }]
    ));
}

#[test]
fn session_switch_resets_watch_and_recovery_posture() {
    let mut state = state_with_selected_session();
    state.session.watch_mode = WatchMode::Poll;
    state.session.recovery = RecoveryState::Reconnecting { attempt: 3 };

    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-2".to_owned())),
    );

    assert_eq!(state.session.watch_mode, WatchMode::Stream);
    assert_eq!(state.session.recovery, RecoveryState::Watching);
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
                pending_approval: None,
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
fn selecting_a_session_keeps_conversation_viewport_so_history_paints() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 100,
            height: 40,
        }),
    );
    let before_height = state.conversation.scrollback.index.total_height();
    let selection = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selection
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("select emits load");

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: vec![
                    ConversationBlock::User(user_block("user-1", 2, "你是谁")),
                    ConversationBlock::Assistant(assistant_block(
                        "assistant-1",
                        3,
                        "我是 zen-agent",
                    )),
                ],
                applied_sequence: 3,
                pending_approval: None,
            },
        }),
    );

    assert_eq!(
        conversation_safe_texts(&state),
        ["你是谁", "我是 zen-agent"]
    );
    assert!(state.conversation.scrollback.index.total_height() > before_height);
    let visible = state
        .conversation
        .scrollback
        .viewport
        .visible_range(&state.conversation.scrollback.index);
    assert!(!visible.paint_segments.is_empty());
}

#[test]
fn second_submit_reconcile_keeps_history_paintable() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 100,
            height: 40,
        }),
    );
    let selection = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selection
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("select emits load");
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: None,
            },
        }),
    );

    state.composer.buffer = "first".to_owned();
    state.composer.cursor = 5;
    let first = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects[0]
        .clone();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: first.id,
            scope: first.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: vec![
                    ConversationBlock::User(user_block("user-1", 1, "first")),
                    ConversationBlock::Assistant(assistant_block("assistant-1", 2, "reply-1")),
                ],
                applied_sequence: 10,
                disposition: SubmitDisposition::Completed,
                pending_approval: None,
            },
        }),
    );

    state.composer.buffer = "second".to_owned();
    state.composer.cursor = 6;
    let second = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects[0]
        .clone();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: second.id,
            scope: second.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: vec![
                    ConversationBlock::User(user_block("user-1", 1, "first")),
                    ConversationBlock::Assistant(assistant_block("assistant-1", 2, "reply-1")),
                    ConversationBlock::User(user_block("user-2", 11, "second")),
                    ConversationBlock::Assistant(assistant_block("assistant-2", 12, "reply-2")),
                ],
                applied_sequence: 20,
                disposition: SubmitDisposition::Completed,
                pending_approval: None,
            },
        }),
    );

    assert_eq!(
        conversation_safe_texts(&state),
        ["first", "reply-1", "second", "reply-2"]
    );
    let visible = state
        .conversation
        .scrollback
        .viewport
        .visible_range(&state.conversation.scrollback.index);
    assert!(!visible.paint_segments.is_empty());
}

#[test]
fn empty_authoritative_resync_removes_stale_conversation() {
    let mut state = state_with_loaded_session();
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 100,
            height: 40,
        }),
    );
    state.conversation.scrollback.replace_all(vec![
        ConversationBlock::User(user_block("user-1", 1, "first")),
        ConversationBlock::Assistant(assistant_block("assistant-1", 2, "reply-1")),
    ]);
    let scope = state.effect_scope();
    let resync = reduce(
        &mut state,
        Action::Service(ServiceAction::SequenceGap {
            scope,
            session_id: "session-1".to_owned(),
            expected: 3,
            observed: 9,
        }),
    )
    .effects
    .into_iter()
    .find(|effect| matches!(effect.kind, EffectKind::ResyncSession { .. }))
    .expect("gap emits resync");
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: resync.id,
            scope: resync.scope,
            result: EffectResult::SessionResynced {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 10,
            },
        }),
    );

    assert!(conversation_safe_texts(&state).is_empty());
    assert_eq!(state.conversation.applied_sequence, 10);
}

#[test]
fn reconcile_keeps_newer_live_tool_block_by_identity_and_revision() {
    let current = vec![
        ConversationBlock::User(user_block("user-1", 1, "question")),
        ConversationBlock::ToolResult(tool_result_block("tool-1", 4, "done")),
    ];
    let incoming = vec![
        ConversationBlock::User(user_block("user-1", 1, "question")),
        ConversationBlock::ToolResult(tool_result_block("tool-1", 3, "running")),
    ];

    let merged = merge_reconciled_blocks(&current, incoming);

    let tool = merged
        .iter()
        .find(|block| block.block_id().0 == "tool-1")
        .expect("tool block is retained");
    assert_eq!(tool.revision(), 4);
    assert_eq!(tool.safe_text(), "done");
}

#[test]
fn reconcile_accepts_newer_service_tool_revision_without_reordering() {
    let current = vec![
        ConversationBlock::User(user_block("user-1", 1, "question")),
        ConversationBlock::ToolResult(tool_result_block("tool-1", 3, "running")),
    ];
    let incoming = vec![
        ConversationBlock::ToolResult(tool_result_block("tool-1", 4, "done")),
        ConversationBlock::Assistant(assistant_block("assistant-1", 5, "complete")),
    ];

    let merged = merge_reconciled_blocks(&current, incoming);

    assert_eq!(merged[0].block_id().0, "user-1");
    assert_eq!(merged[1].block_id().0, "tool-1");
    assert_eq!(merged[1].revision(), 4);
    assert_eq!(merged[1].safe_text(), "done");
    assert_eq!(merged[2].block_id().0, "assistant-1");
}

#[test]
fn zero_size_resize_does_not_clear_conversation_viewport() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 100,
            height: 40,
        }),
    );
    let before = state.conversation.scrollback.layout.width;
    assert!(before > 0);

    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 100,
            height: 1,
        }),
    );

    assert_eq!(state.conversation.scrollback.layout.width, before);
}

#[test]
fn submit_while_selected_session_is_loading_keeps_draft() {
    let mut state = state_with_selected_session();
    state.composer.buffer = "hello".to_owned();
    state.composer.cursor = state.composer.buffer.len();

    let reduction = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );

    assert!(reduction.effects.is_empty());
    assert_eq!(state.composer.buffer, "hello");
    assert_eq!(state.composer.submission, SubmissionState::Idle);
    assert_eq!(state.conversation.pending_user, None);
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::InvalidAction)
    );
}

#[test]
fn submit_reconcile_keeps_live_assistant_when_transcript_omits_it() {
    let (mut state, submit) = pending_submit_state();
    let scope = submit.scope.clone();
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(ProjectedServiceBatch {
            scope: scope.clone(),
            session_id: "session-1".to_owned(),
            through_sequence: 5,
            conversation: vec![
                ConversationBlock::User(user_block("user-1", 4, "hello")),
                ConversationBlock::Assistant(assistant_block("assistant-1", 5, "你好，我是助手")),
            ],
            stream_postures: Vec::new(),
            task: None,
            tool: None,
            approval: None,
            error: None,
            execution_todo: None,
            approval_event: None,
        })),
    );
    assert_eq!(conversation_safe_texts(&state), ["hello", "你好，我是助手"]);

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: vec![ConversationBlock::User(user_block("user-1", 4, "hello"))],
                applied_sequence: 8,
                disposition: SubmitDisposition::Completed,
                pending_approval: None,
            },
        }),
    );

    assert_eq!(conversation_safe_texts(&state), ["hello", "你好，我是助手"]);
    assert!(state.conversation.scrollback.viewport.follow());
    assert_eq!(state.conversation.applied_sequence, 8);
    assert_eq!(state.conversation.pending_user, None);
    assert_eq!(state.composer.submission, SubmissionState::Idle);
}

#[test]
fn submit_without_session_retains_message_while_creating_session() {
    let mut state = AppState::default();
    state.composer.buffer = "hello".to_owned();
    state.composer.cursor = state.composer.buffer.len();

    let reduction = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit {
            skills: vec!["review".to_owned()],
        }),
    );

    assert!(reduction.state_changed);
    assert_eq!(reduction.effects.len(), 1);
    assert!(matches!(
        reduction.effects[0].kind,
        EffectKind::CreateSession
    ));
    assert_eq!(reduction.effects[0].scope, EffectScope::root());
    assert_eq!(state.composer.buffer, "");
    assert_eq!(
        state.session.creation,
        SessionCreationState::Creating {
            pending: Some(zen_agent_tui_app::app::PendingFirstSubmit {
                text: "hello".to_owned(),
                skills: vec!["review".to_owned()],
            }),
        }
    );
    assert!(state.validate().is_ok());
}

#[test]
fn create_session_failure_restores_exact_first_message() {
    let mut state = AppState::default();
    state.composer.buffer = "  hello\nworld  ".to_owned();
    state.composer.cursor = state.composer.buffer.len();

    let create = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit {
            skills: vec!["review".to_owned()],
        }),
    )
    .effects
    .remove(0);
    let reduction = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: create.id,
            scope: create.scope,
            result: EffectResult::Failed(EffectFailureCode::CreateSessionFailed),
        }),
    );

    assert!(reduction.state_changed);
    assert!(reduction.effects.is_empty());
    assert_eq!(state.composer.buffer, "  hello\nworld  ");
    assert_eq!(state.composer.cursor, state.composer.buffer.len());
    assert_eq!(state.session.creation, SessionCreationState::Idle);
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::EffectFailed(
            EffectFailureCode::CreateSessionFailed
        ))
    );
    assert!(state.validate().is_ok());
}

#[test]
fn created_session_load_failure_restores_exact_first_message() {
    let mut state = AppState::default();
    state.composer.buffer = "你好\nworld".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let create = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects
    .remove(0);
    let created = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: create.id,
            scope: create.scope,
            result: EffectResult::SessionCreated {
                session_id: "session-new".to_owned(),
            },
        }),
    );
    let load = created
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("created session is loaded");

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::Failed(EffectFailureCode::LoadSessionFailed),
        }),
    );

    assert_eq!(state.composer.buffer, "你好\nworld");
    assert_eq!(state.composer.cursor, state.composer.buffer.len());
    assert_eq!(state.session.creation, SessionCreationState::Idle);
    assert_eq!(
        state.session.loading,
        zen_agent_tui_app::app::SessionLoading::Idle
    );
    assert!(state.validate().is_ok());
}

#[test]
fn created_session_load_starts_watch_before_retained_submit() {
    let mut state = AppState::default();
    state.composer.buffer = "hello".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let create = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit {
            skills: vec!["review".to_owned()],
        }),
    )
    .effects
    .remove(0);

    let created = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: create.id,
            scope: create.scope,
            result: EffectResult::SessionCreated {
                session_id: "session-new".to_owned(),
            },
        }),
    );
    let load = created
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("created session is loaded")
        .clone();
    assert_eq!(
        state.session.creation,
        SessionCreationState::LoadingCreated {
            session_id: "session-new".to_owned(),
            pending: Some(zen_agent_tui_app::app::PendingFirstSubmit {
                text: "hello".to_owned(),
                skills: vec!["review".to_owned()],
            }),
        }
    );

    let loaded = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-new".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: None,
            },
        }),
    );

    assert_eq!(loaded.effects.len(), 3);
    assert!(matches!(
        &loaded.effects[0].kind,
        EffectKind::WatchEvents { session_id, after_sequence: 0 }
            if session_id == "session-new"
    ));
    assert!(matches!(
        &loaded.effects[1].kind,
        EffectKind::SubmitPrompt { session_id, text, skills }
            if session_id == "session-new" && text == "hello" && skills == &["review"]
    ));
    assert!(matches!(&loaded.effects[2].kind, EffectKind::LoadExecutionTodo { session_id } if session_id == "session-new"));
    assert_eq!(state.session.creation, SessionCreationState::Idle);
    assert_eq!(state.composer.buffer, "");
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
fn composer_is_locked_while_first_submit_creates_a_session() {
    let mut state = AppState::default();
    state.composer.buffer = "original".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );

    let before = state.clone();
    let reduction = reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("overwritten".to_owned())),
    );

    assert!(!reduction.state_changed);
    assert!(reduction.effects.is_empty());
    assert_eq!(state, before);
}

#[test]
fn new_slash_creates_an_empty_session() {
    let mut state = AppState::default();
    state.composer.buffer = "/new".to_owned();
    state.composer.cursor = state.composer.buffer.len();

    let reduction = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    );

    assert_eq!(state.composer.buffer, "");
    assert_eq!(
        state.session.creation,
        SessionCreationState::Creating { pending: None }
    );
    assert_eq!(reduction.effects.len(), 1);
    assert!(matches!(
        reduction.effects[0].kind,
        EffectKind::CreateSession
    ));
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
    let mut state = state_with_loaded_session();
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
    let mut state = state_with_loaded_session();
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
                pending_approval: None,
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
    let mut state = state_with_loaded_session();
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
    let mut state = state_with_loaded_session();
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
                pending_approval: None,
            },
        }),
    );

    assert_eq!(state, before);
    assert!(!reduction.state_changed);
}

#[test]
fn composer_insert_delete_and_cursor_moves_preserve_utf8_boundaries() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Composer(ComposerAction::ReplaceBuffer("a好b".to_owned())),
    );

    reduce(&mut state, Action::Composer(ComposerAction::MoveLeft));
    reduce(&mut state, Action::Composer(ComposerAction::Backspace));
    assert_eq!(state.composer.buffer, "ab");
    assert_eq!(state.composer.cursor, 1);

    reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("你".to_owned())),
    );
    assert_eq!(state.composer.buffer, "a你b");
    assert_eq!(state.composer.cursor, "a你".len());

    reduce(&mut state, Action::Composer(ComposerAction::MoveLeft));
    reduce(&mut state, Action::Composer(ComposerAction::Delete));
    assert_eq!(state.composer.buffer, "ab");
    assert_eq!(state.composer.cursor, 1);
    assert!(state.validate().is_ok());
}

#[test]
fn alt_enter_action_inserts_a_newline_without_submitting() {
    let mut state = state_with_selected_session();
    reduce(
        &mut state,
        Action::Composer(ComposerAction::ReplaceBuffer("hello".to_owned())),
    );

    let reduction = reduce(&mut state, Action::Composer(ComposerAction::InsertNewline));

    assert_eq!(state.composer.buffer, "hello\n");
    assert_eq!(state.composer.submission, SubmissionState::Idle);
    assert!(reduction.effects.is_empty());
    assert!(state.validate().is_ok());
}

#[test]
fn activate_on_composer_submits_with_configured_preview_skills() {
    let mut state = state_with_loaded_session();
    reduce(
        &mut state,
        Action::Composer(ComposerAction::ConfigureSkills(vec![
            "skill.safe".to_owned()
        ])),
    );
    reduce(
        &mut state,
        Action::Composer(ComposerAction::ReplaceBuffer("hello".to_owned())),
    );

    let reduction = reduce(&mut state, Action::Navigation(NavigationAction::Activate));

    assert!(matches!(
        &reduction.effects[0].kind,
        EffectKind::SubmitPrompt { skills, .. } if skills == &["skill.safe".to_owned()]
    ));
    assert!(matches!(
        state.composer.submission,
        SubmissionState::Pending { .. }
    ));
}

#[test]
fn session_highlight_wraps_and_activate_selects_the_highlighted_session() {
    let mut state = AppState::default();
    state.session.summaries = vec![
        SessionSummary {
            session_id: "session-1".to_owned(),
            title: "one".to_owned(),
        },
        SessionSummary {
            session_id: "session-2".to_owned(),
            title: "two".to_owned(),
        },
    ];
    state.session.highlighted_index = Some(0);
    state.focus = FocusTarget::Sessions;

    reduce(
        &mut state,
        Action::Session(SessionAction::HighlightPrevious),
    );
    assert_eq!(state.session.highlighted_index, Some(1));
    reduce(&mut state, Action::Session(SessionAction::HighlightNext));
    assert_eq!(state.session.highlighted_index, Some(0));
    reduce(&mut state, Action::Session(SessionAction::HighlightNext));

    let reduction = reduce(
        &mut state,
        Action::Session(SessionAction::ActivateHighlighted),
    );
    assert_eq!(
        state.session.selected_session_id.as_deref(),
        Some("session-2")
    );
    assert!(matches!(
        &reduction.effects[1].kind,
        EffectKind::LoadSession { session_id } if session_id == "session-2"
    ));
    assert!(state.validate().is_ok());
}

#[test]
fn sessions_list_completion_highlights_the_selected_summary() {
    let mut state = AppState::default();
    state.session.selected_session_id = Some("session-2".to_owned());
    let bootstrap = reduce(
        &mut state,
        Action::Bootstrap {
            watch_mode: WatchMode::Stream,
        },
    );
    let list = bootstrap
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::ListSessions))
        .expect("bootstrap emits list");

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: list.id,
            scope: list.scope,
            result: EffectResult::SessionsListed(vec![
                SessionSummary {
                    session_id: "session-1".to_owned(),
                    title: "one".to_owned(),
                },
                SessionSummary {
                    session_id: "session-2".to_owned(),
                    title: "two".to_owned(),
                },
            ]),
        }),
    );

    assert_eq!(state.session.highlighted_index, Some(1));
    assert!(state.validate().is_ok());
}

#[test]
fn escape_closes_command_help_and_drawer_overlays_before_chat() {
    for kind in [
        OverlayKind::Command,
        OverlayKind::Help,
        OverlayKind::Sessions,
        OverlayKind::Context,
    ] {
        let mut state = AppState::default();
        let original_focus = state.focus;
        reduce(
            &mut state,
            Action::Navigation(NavigationAction::OpenOverlay(kind)),
        );
        assert_eq!(state.overlay.map(|overlay| overlay.kind), Some(kind));

        let closed = reduce(&mut state, Action::Navigation(NavigationAction::Escape));
        assert!(closed.state_changed);
        assert_eq!(state.overlay, None);
        assert_eq!(state.focus, original_focus);

        let before = state.clone();
        let idle_escape = reduce(&mut state, Action::Navigation(NavigationAction::Escape));
        assert_eq!(state, before);
        assert!(!idle_escape.state_changed);
    }
}

#[test]
fn overlay_blocks_composer_session_and_conversation_actions() {
    let mut state = AppState::default();
    state.session.summaries = vec![SessionSummary {
        session_id: "session-1".to_owned(),
        title: "one".to_owned(),
    }];
    state.session.highlighted_index = Some(0);
    state
        .conversation
        .scrollback
        .replace_all(vec![ConversationBlock::Assistant(assistant_block(
            "block-1", 1, "hello",
        ))]);
    reduce(
        &mut state,
        Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Help)),
    );
    let before = state.clone();

    for action in [
        Action::Composer(ComposerAction::InsertText("x".to_owned())),
        Action::Session(SessionAction::HighlightNext),
        Action::Chat(zen_agent_tui_app::app::ChatAction::ScrollBy(1)),
        Action::Navigation(NavigationAction::MoveNext),
    ] {
        let reduction = reduce(&mut state, action);
        assert!(!reduction.state_changed);
        assert!(reduction.effects.is_empty());
        assert_eq!(state, before);
    }
}

#[test]
fn sessions_drawer_allows_its_own_highlight_and_activate_actions() {
    let mut state = AppState::default();
    state.session.summaries = vec![
        SessionSummary {
            session_id: "session-1".to_owned(),
            title: "one".to_owned(),
        },
        SessionSummary {
            session_id: "session-2".to_owned(),
            title: "two".to_owned(),
        },
    ];
    state.session.highlighted_index = Some(0);
    reduce(
        &mut state,
        Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Sessions)),
    );

    reduce(&mut state, Action::Navigation(NavigationAction::MoveNext));
    assert_eq!(state.session.highlighted_index, Some(1));

    let activated = reduce(&mut state, Action::Navigation(NavigationAction::Activate));
    assert_eq!(
        state.session.selected_session_id.as_deref(),
        Some("session-2")
    );
    assert!(matches!(
        &activated.effects[1].kind,
        EffectKind::LoadSession { session_id } if session_id == "session-2"
    ));
    assert_eq!(state.overlay, None);
    assert_eq!(state.focus, FocusTarget::Composer);
}

#[test]
fn activating_the_current_session_from_the_sessions_overlay_returns_to_chat() {
    let mut state = AppState::default();
    state.session.summaries = vec![SessionSummary {
        session_id: "session-1".to_owned(),
        title: "one".to_owned(),
    }];
    state.session.highlighted_index = Some(0);
    state.session.selected_session_id = Some("session-1".to_owned());
    reduce(
        &mut state,
        Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Sessions)),
    );
    assert!(state.overlay.is_some());

    let reduction = reduce(&mut state, Action::Navigation(NavigationAction::Activate));
    assert_eq!(state.overlay, None);
    assert_eq!(state.focus, FocusTarget::Composer);
    assert!(reduction.effects.is_empty());
}

#[test]
fn row_scroll_saturates_and_follow_resumes_at_bottom() {
    let mut state = AppState::default();
    state.focus = FocusTarget::Conversation;
    state.conversation.scrollback.resize(20, 1);
    state.conversation.scrollback.replace_all(
        (0..3)
            .map(|index| {
                ConversationBlock::Assistant(assistant_block(
                    &format!("block-{index}"),
                    index,
                    "text",
                ))
            })
            .collect(),
    );

    reduce(
        &mut state,
        Action::Chat(zen_agent_tui_app::app::ChatAction::ScrollBy(8)),
    );
    assert_eq!(state.conversation.scrollback.viewport.top_row(), 0);
    assert!(!state.conversation.scrollback.viewport.follow());

    reduce(&mut state, Action::Navigation(NavigationAction::MoveNext));
    assert_eq!(state.conversation.scrollback.viewport.top_row(), 1);
    reduce(
        &mut state,
        Action::Chat(zen_agent_tui_app::app::ChatAction::ScrollBy(-8)),
    );
    assert_eq!(state.conversation.scrollback.viewport.top_row(), 2);
    assert!(state.conversation.scrollback.viewport.follow());
}

#[test]
fn ctrl_c_interrupts_once_while_pending() {
    let (mut state, _) = pending_submit_state();

    let first = reduce(
        &mut state,
        Action::Navigation(NavigationAction::InterruptOrClear),
    );
    assert!(state.composer.interrupt_pending);
    assert_eq!(first.effects.len(), 1);
    assert!(matches!(
        &first.effects[0].kind,
        EffectKind::InterruptSession { session_id } if session_id == "session-1"
    ));

    let before = state.clone();
    let second = reduce(
        &mut state,
        Action::Navigation(NavigationAction::InterruptOrClear),
    );
    assert_eq!(state, before);
    assert!(!second.state_changed);
    assert!(second.effects.is_empty());
}

#[test]
fn ctrl_c_clears_idle_non_empty_composer() {
    let mut state = AppState::default();
    state.composer.buffer = "draft".to_owned();
    state.composer.cursor = state.composer.buffer.len();

    reduce(
        &mut state,
        Action::Navigation(NavigationAction::InterruptOrClear),
    );

    assert!(state.composer.buffer.is_empty());
    assert_eq!(state.composer.cursor, 0);
}

#[test]
fn ctrl_c_on_idle_empty_composer_emits_use_ctrl_q_notice() {
    let mut state = AppState::default();

    reduce(
        &mut state,
        Action::Navigation(NavigationAction::InterruptOrClear),
    );

    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::UseCtrlQToQuit)
    );
}

#[test]
fn interrupt_completion_and_failure_clear_interrupt_pending() {
    let (mut interrupted_state, submit) = pending_submit_state();
    let interrupt = reduce(
        &mut interrupted_state,
        Action::Navigation(NavigationAction::InterruptOrClear),
    )
    .effects[0]
        .clone();

    reduce(
        &mut interrupted_state,
        Action::EffectCompleted(EffectCompletion {
            id: interrupt.id,
            scope: interrupt.scope.clone(),
            result: EffectResult::Interrupted {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 1,
            },
        }),
    );
    assert!(!interrupted_state.composer.interrupt_pending);
    assert_eq!(interrupted_state.composer.submission, SubmissionState::Idle);
    assert_eq!(interrupted_state.conversation.pending_user, None);
    let late_submit = reduce(
        &mut interrupted_state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: vec![ConversationBlock::Assistant(assistant_block(
                    "late", 2, "late",
                ))],
                applied_sequence: 2,
                disposition: SubmitDisposition::Completed,
                pending_approval: None,
            },
        }),
    );
    assert!(!late_submit.state_changed);
    assert!(interrupted_state
        .conversation
        .scrollback
        .store
        .blocks()
        .is_empty());

    let (mut failed_state, _) = pending_submit_state();
    let interrupt = reduce(
        &mut failed_state,
        Action::Navigation(NavigationAction::InterruptOrClear),
    )
    .effects[0]
        .clone();
    reduce(
        &mut failed_state,
        Action::EffectCompleted(EffectCompletion {
            id: interrupt.id,
            scope: interrupt.scope,
            result: EffectResult::Failed(EffectFailureCode::InterruptFailed),
        }),
    );
    assert!(!failed_state.composer.interrupt_pending);
    assert!(matches!(
        failed_state.composer.submission,
        SubmissionState::Pending { .. }
    ));
    assert!(failed_state.conversation.pending_user.is_some());
    assert!(failed_state.validate().is_ok());
}

#[test]
fn loading_a_session_keeps_task_and_tool_status_only_in_context() {
    let mut state = AppState::default();
    let selection = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selection
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("select emits load");
    let meta = BlockMeta {
        id: BlockId("status".to_owned()),
        revision: 1,
        stream_key: None,
        sequence_no: Some(1),
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    };
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: vec![
                    ConversationBlock::TaskStatus(TaskStatusBlock {
                        meta: meta.clone(),
                        task_id: "task-1".to_owned(),
                        state: "FAILED".to_owned(),
                        fields: Vec::new(),
                    }),
                    ConversationBlock::ToolCall(ToolCallBlock {
                        meta,
                        tool_name: "native.git.status".to_owned(),
                        state: "FAILED".to_owned(),
                        summary: "native.git.status sandbox.backend_unavailable".to_owned(),
                    }),
                ],
                applied_sequence: 2,
                pending_approval: None,
            },
        }),
    );

    let task = state
        .context
        .task
        .expect("loaded task must appear in context");
    assert_eq!(task.task_id, "task-1");
    assert_eq!(task.state, "FAILED");
    let tool = state
        .context
        .tool
        .expect("loaded tool must appear in context");
    assert_eq!(tool.tool_name, "native.git.status");
    assert!(tool.summary.contains("sandbox.backend_unavailable"));
    assert!(!state
        .conversation
        .scrollback
        .store
        .blocks()
        .iter()
        .any(|block| matches!(
            block,
            ConversationBlock::TaskStatus(_) | ConversationBlock::ToolCall(_)
        )));
}

#[test]
fn page_scroll_moves_the_focused_context_panel() {
    let mut state = AppState::default();
    state.focus = FocusTarget::Context;
    state.context.task = Some(TaskStatusBlock {
        meta: BlockMeta {
            id: BlockId("scroll-task".to_owned()),
            revision: 1,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        task_id: "task-1".to_owned(),
        state: "RUNNING".to_owned(),
        fields: (0..40)
            .map(|index| zen_agent_presentation::PresentationField {
                key: "reason",
                value: format!("line {index}"),
            })
            .collect(),
    });
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 140,
            height: 30,
        }),
    );

    reduce(
        &mut state,
        Action::Chat(zen_agent_tui_app::app::ChatAction::ScrollBy(-8)),
    );
    assert_eq!(state.context.scroll_offset, 8);

    reduce(
        &mut state,
        Action::Chat(zen_agent_tui_app::app::ChatAction::ScrollBy(3)),
    );
    assert_eq!(state.context.scroll_offset, 5);

    reduce(
        &mut state,
        Action::Chat(zen_agent_tui_app::app::ChatAction::ScrollBy(-1000)),
    );
    let bottom = state.context.scroll_offset;
    assert!(bottom > 0);
    assert!(
        bottom < 1000,
        "stored offset must stop at the last visible row"
    );
    let beyond_bottom = reduce(
        &mut state,
        Action::Chat(zen_agent_tui_app::app::ChatAction::ScrollBy(-1000)),
    );
    assert!(!beyond_bottom.state_changed);
    assert_eq!(state.context.scroll_offset, bottom);
    reduce(
        &mut state,
        Action::Chat(zen_agent_tui_app::app::ChatAction::ScrollBy(1)),
    );
    assert_eq!(state.context.scroll_offset, bottom - 1);
}

fn daily_skill_state() -> AppState {
    use zen_agent_client::*;
    let mut state = state_with_loaded_session();
    state.route =
        zen_agent_tui_app::app::Route::WorkView(zen_agent_tui_app::app::WorkViewKind::Skills);
    state.skills_view.data =
        zen_agent_tui_app::app::LoadState::Ready(zen_agent_tui_app::app::SkillsViewData {
            usage: Some(SessionSkillUsageSnapshot {
                session_id: "session-1".into(),
                revision: Some(0),
                daily_use_ui_enabled: true,
                catalog_available: true,
                selection_available: true,
                sources_available: true,
                evidence_available: true,
                last_turn_id: None,
                items: vec![SkillUsageItemSnapshot {
                    skill_name: "skill.demo".into(),
                    display_name: "demo".into(),
                    purpose: "safe".into(),
                    admission: SkillUsageAdmission::Ready,
                    selection: SkillUsageSelection::None,
                    last_turn: SkillUsageLastTurn::NoTurn,
                    last_turn_reason_codes: vec![],
                    sources: vec![],
                    reason_codes: vec![],
                    missing_requirement_names: vec![],
                    primary_action: SkillUsageAction::Use,
                    removal_available: false,
                    capabilities: SkillActionCapabilities {
                        can_use: true,
                        primary_action: SkillUsageAction::Use,
                        ..SkillActionCapabilities::default()
                    },
                    reasons: vec![],
                    truncated: false,
                    omitted_count: 0,
                }],
                next_page_token: None,
                generated_at_unix_secs: 0,
                truncated: false,
                omitted_count: 0,
            }),
            summary: vec![],
            rows: vec![],
        });
    state
}
fn daily_skill_review() -> zen_agent_client::SkillUseReviewSnapshot {
    use zen_agent_client::*;
    SkillUseReviewSnapshot {
        session_id: "session-1".into(),
        skill_name: "skill.demo".into(),
        expected_revision: 0,
        outcome: SkillUseOutcome::ConfirmationRequired,
        proposal_id: Some("proposal-1".into()),
        expires_at_unix_secs: Some(100),
        purpose: "safe".into(),
        source: "workspace".into(),
        version: None,
        content_identity_digest: Some("sha256:fixture".into()),
        warnings: vec![],
        missing_requirement_names: vec![],
        reason_codes: vec![],
        primary_action: SkillUsageAction::Confirm,
        capabilities: SkillActionCapabilities {
            can_confirm: true,
            primary_action: SkillUsageAction::Confirm,
            ..SkillActionCapabilities::default()
        },
        reasons: vec![],
        truncated: false,
        omitted_count: 0,
    }
}

fn skill_page(next_page_token: Option<&str>) -> zen_agent_tui_app::app::SkillsViewData {
    let zen_agent_tui_app::app::LoadState::Ready(mut data) = daily_skill_state().skills_view.data
    else {
        panic!("expected ready skill page");
    };
    data.usage.as_mut().unwrap().next_page_token = next_page_token.map(str::to_owned);
    data
}

fn complete_skill_page(state: &mut AppState, effect: Effect, result: EffectResult) {
    reduce(
        state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: effect.scope,
            result,
        }),
    );
}

fn skill_page_key(state: &mut AppState, key: &str) -> Reduction {
    reduce(
        state,
        Action::Composer(ComposerAction::InsertText(key.to_owned())),
    )
}

#[test]
fn skill_pagination_starts_fresh_after_refresh_reopen_or_session_switch() {
    use zen_agent_tui_app::app::{LoadState, OperatorAction, WorkViewKind};

    for action in [
        Action::Operator(OperatorAction::Refresh),
        Action::Operator(OperatorAction::Open(WorkViewKind::Skills)),
        Action::Session(SessionAction::Select("session-2".to_owned())),
    ] {
        let mut state = daily_skill_state();
        state.skills_view.data = LoadState::Ready(skill_page(Some("next")));
        let next = skill_page_key(&mut state, "]").effects.remove(0);
        complete_skill_page(
            &mut state,
            next,
            EffectResult::SkillsFetched(skill_page(None)),
        );
        assert_eq!(state.skill_current_page_token.as_deref(), Some("next"));

        let reset = reduce(&mut state, action);
        assert!(!reset.effects.is_empty());
        assert!(state.skill_page_history.is_empty());
        assert_eq!(state.skill_current_page_token, None);
        assert!(skill_page_key(&mut state, "[").effects.is_empty());
    }
}

#[test]
fn skill_pagination_keeps_the_displayed_page_when_navigation_fails() {
    use zen_agent_tui_app::app::LoadState;

    let mut state = daily_skill_state();
    state.skills_view.data = LoadState::Ready(skill_page(Some("next")));
    let next = skill_page_key(&mut state, "]").effects.remove(0);
    assert!(state.skill_page_history.is_empty());
    assert_eq!(state.skill_current_page_token, None);
    assert!(skill_page_key(&mut state, "[").effects.is_empty());
    complete_skill_page(
        &mut state,
        next,
        EffectResult::SkillsFetched(skill_page(None)),
    );
    assert_eq!(state.skill_current_page_token.as_deref(), Some("next"));
    assert_eq!(state.skill_page_history, vec![None]);

    let previous = skill_page_key(&mut state, "[").effects.remove(0);
    assert_eq!(
        previous.kind,
        EffectKind::FetchSkills {
            refresh_catalog: false
        }
    );
    complete_skill_page(
        &mut state,
        previous,
        EffectResult::Failed(EffectFailureCode::OperatorFetchFailed),
    );
    assert_eq!(state.skills_view.data, LoadState::Ready(skill_page(None)));
    assert_eq!(state.skill_current_page_token.as_deref(), Some("next"));
    assert_eq!(state.skill_page_history, vec![None]);

    let retry = skill_page_key(&mut state, "[").effects.remove(0);
    complete_skill_page(
        &mut state,
        retry,
        EffectResult::SkillsFetched(skill_page(Some("next"))),
    );
    assert_eq!(state.skill_current_page_token, None);
    assert!(state.skill_page_history.is_empty());
}

#[test]
fn skill_refresh_discards_an_in_flight_page() {
    use zen_agent_tui_app::app::{LoadState, OperatorAction};

    let mut state = daily_skill_state();
    state.skills_view.data = LoadState::Ready(skill_page(Some("old-next")));
    let next = skill_page_key(&mut state, "]").effects.remove(0);
    let refresh = reduce(&mut state, Action::Operator(OperatorAction::Refresh))
        .effects
        .remove(0);
    assert_eq!(
        refresh.kind,
        EffectKind::FetchSkills {
            refresh_catalog: true,
        }
    );
    complete_skill_page(
        &mut state,
        next,
        EffectResult::SkillsFetched(skill_page(None)),
    );
    assert_eq!(
        state.skills_view.data,
        LoadState::Loading {
            effect_id: refresh.id,
        }
    );
    complete_skill_page(
        &mut state,
        refresh,
        EffectResult::SkillsFetched(skill_page(Some("new-next"))),
    );
    assert_eq!(state.skill_current_page_token, None);
    assert!(state.skill_page_history.is_empty());
    assert_eq!(
        skill_page_key(&mut state, "]").effects.remove(0).kind,
        EffectKind::FetchSkillUsagePage {
            page_token: "new-next".into(),
        }
    );
}
#[test]
fn daily_skill_cancel_and_session_switch_ignore_late_prepare() {
    use zen_agent_tui_app::app::SkillReviewAction;
    for switch in [false, true] {
        let mut state = daily_skill_state();
        let prepare = reduce(
            &mut state,
            Action::SkillReview(SkillReviewAction::Prepare("skill.demo".into())),
        )
        .effects
        .remove(0);
        assert!(reduce(
            &mut state,
            Action::SkillReview(SkillReviewAction::Prepare("skill.demo".into()))
        )
        .effects
        .is_empty());
        if switch {
            reduce(
                &mut state,
                Action::Session(SessionAction::Select("session-2".into())),
            );
        } else {
            reduce(&mut state, Action::SkillReview(SkillReviewAction::Cancel));
        }
        reduce(
            &mut state,
            Action::EffectCompleted(EffectCompletion {
                id: prepare.id,
                scope: prepare.scope,
                result: EffectResult::SkillUsePrepared(daily_skill_review()),
            }),
        );
        assert!(state.skill_review.is_none());
        assert!(
            reduce(&mut state, Action::SkillReview(SkillReviewAction::Confirm))
                .effects
                .is_empty()
        );
    }
}
#[test]
fn daily_skill_only_current_review_can_confirm_once() {
    use zen_agent_tui_app::app::SkillReviewAction;
    let mut state = daily_skill_state();
    let prepare = reduce(
        &mut state,
        Action::SkillReview(SkillReviewAction::Prepare("skill.demo".into())),
    )
    .effects
    .remove(0);
    assert!(
        reduce(&mut state, Action::SkillReview(SkillReviewAction::Confirm))
            .effects
            .is_empty()
    );
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: prepare.id,
            scope: prepare.scope,
            result: EffectResult::SkillUsePrepared(daily_skill_review()),
        }),
    );
    let accepted = reduce(&mut state, Action::SkillReview(SkillReviewAction::Confirm));
    assert_eq!(accepted.effects.len(), 1);
    assert!(state.confirmation.is_none());
    let EffectKind::ConfirmSkillUse { request } = &accepted.effects[0].kind else {
        panic!("one inline confirmation");
    };
    assert_eq!(request.proposal_id, "proposal-1");
    assert_eq!(request.expected_revision, 0);
    assert!(
        reduce(&mut state, Action::SkillReview(SkillReviewAction::Confirm))
            .effects
            .is_empty()
    );
    assert!(
        reduce(&mut state, Action::SkillReview(SkillReviewAction::Reject))
            .effects
            .is_empty()
    );
}
