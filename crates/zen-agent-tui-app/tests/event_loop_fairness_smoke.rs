use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use zen_agent_client::snapshots::ApprovalRequestSnapshot;
use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, ChatEventInput, ChatEventPayload, CollapsePosture,
    MessageBlock, PresentationField, Sensitivity,
};
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ApprovalChoice, ComposerAction, ConnectionState, ConversationBlock,
    DirtyRegions, FocusTarget, NavigationAction, OverlayKind, RecoveryState, SessionAction,
    SubmitDisposition, TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectExecutor, EffectId, EffectKind, EffectResult, EffectScope,
    LoadedApproval,
};
use zen_agent_tui_app::runtime::{
    CycleControl, EffectDispatcher, RuntimeDriver, RuntimeIngress, RuntimeRenderer,
    ScopedServiceBatch, TimerEvent, SERVICE_EVENTS_PER_CYCLE,
};

type DrawRecord = (Option<String>, u64);
type RecordedDraws = Arc<Mutex<Vec<DrawRecord>>>;

#[derive(Clone, Default)]
struct RecordingDispatcher {
    effects: Arc<Mutex<Vec<Effect>>>,
}

impl EffectDispatcher for RecordingDispatcher {
    fn dispatch(&mut self, effect: Effect) {
        self.effects.lock().unwrap().push(effect);
    }
}

#[derive(Clone, Default)]
struct RecordingRenderer {
    draws: RecordedDraws,
}

impl RuntimeRenderer for RecordingRenderer {
    type Error = Infallible;

    fn draw(&mut self, state: &AppState) -> Result<(), Self::Error> {
        self.draws.lock().unwrap().push((
            state.session.selected_session_id.clone(),
            state.conversation.applied_sequence,
        ));
        Ok(())
    }
}

struct RuntimeHarness {
    driver: RuntimeDriver<RecordingDispatcher, RecordingRenderer>,
    ingress: RuntimeIngress,
    executor: EffectExecutor,
    effects: Arc<Mutex<Vec<Effect>>>,
    draws: RecordedDraws,
    scope: EffectScope,
    watch_id: EffectId,
}

impl RuntimeHarness {
    async fn new() -> Self {
        let mut state = AppState::default();
        let selection = reduce(
            &mut state,
            Action::Session(SessionAction::Select("session-1".to_owned())),
        );
        let load = selection.effects[1].clone();
        let scope = state.effect_scope();

        let (executor, completion_rx) = EffectExecutor::new();
        let (ingress, queues) = RuntimeIngress::new(completion_rx);
        let dispatcher = RecordingDispatcher::default();
        let renderer = RecordingRenderer::default();
        let effects = dispatcher.effects.clone();
        let draws = renderer.draws.clone();
        let mut driver = RuntimeDriver::new(state, queues, dispatcher, renderer);

        assert_eq!(
            driver.dispatch_action(Action::EffectCompleted(EffectCompletion {
                id: load.id,
                scope: load.scope,
                result: EffectResult::SessionLoaded {
                    session_id: "session-1".to_owned(),
                    blocks: Vec::new(),
                    applied_sequence: 0,
                    pending_approval: None,
                },
            })),
            CycleControl::Continue
        );
        let watch_id = effects.lock().unwrap().last().unwrap().id;
        driver.run_cycle().await.unwrap();
        assert_eq!(driver.state().dirty, DirtyRegions::NONE);

        Self {
            driver,
            ingress,
            executor,
            effects,
            draws,
            scope,
            watch_id,
        }
    }

    fn batch(&self, events: Vec<ChatEventInput>) -> ScopedServiceBatch {
        ScopedServiceBatch {
            effect_id: self.watch_id,
            scope: self.scope.clone(),
            session_id: "session-1".to_owned(),
            effective_mode: WatchMode::Stream,
            notice_code: None,
            events,
        }
    }

    fn stale_batch(&self, sequence_no: u64) -> ScopedServiceBatch {
        let mut batch = self.batch(vec![delta(sequence_no)]);
        batch.effect_id = EffectId(self.watch_id.0 + 1000);
        batch
    }

    fn draw_count(&self) -> usize {
        self.draws.lock().unwrap().len()
    }
}

fn user_prompt(sequence_no: u64, text: &str) -> ChatEventInput {
    ChatEventInput {
        session_id: "session-1".to_owned(),
        sequence_no,
        event_type: "UserPromptSubmitted".to_owned(),
        recorded_at: format!("2026-08-08T00:00:{:02}Z", sequence_no % 60),
        payload: ChatEventPayload::UserPrompt {
            text: text.to_owned(),
        },
    }
}

fn message_block(id: &str, sequence: u64, text: &str) -> MessageBlock {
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

fn delta(sequence_no: u64) -> ChatEventInput {
    ChatEventInput {
        session_id: "session-1".to_owned(),
        sequence_no,
        event_type: "AssistantDelta".to_owned(),
        recorded_at: format!("2026-08-08T00:00:{:02}Z", sequence_no % 60),
        payload: ChatEventPayload::AssistantDelta {
            stream_id: "turn-1".to_owned(),
            accumulated_text: format!("text-{sequence_no}"),
        },
    }
}

#[tokio::test]
async fn terminal_is_checked_before_and_after_at_most_sixty_four_service_events() {
    let mut harness = RuntimeHarness::new().await;
    for sequence in 1..=1024 {
        harness
            .ingress
            .try_send_service(harness.batch(vec![delta(sequence)]))
            .unwrap();
    }
    harness
        .ingress
        .send_terminal(TerminalAction::Resized {
            width: 90,
            height: 30,
        })
        .await
        .unwrap();

    let report = harness.driver.run_cycle().await.unwrap();

    assert!(report.terminal_checks >= 2);
    assert!(report.service_events <= SERVICE_EVENTS_PER_CYCLE);
    assert_eq!(report.service_events, SERVICE_EVENTS_PER_CYCLE);
    assert_eq!(SERVICE_EVENTS_PER_CYCLE, 64);
    assert_eq!(harness.driver.terminal_size(), Some((90, 30)));
}

#[tokio::test]
async fn semantic_navigation_is_reduced_during_service_flood() {
    let mut harness = RuntimeHarness::new().await;
    for sequence in 1..=128 {
        harness
            .ingress
            .try_send_service(harness.batch(vec![delta(sequence)]))
            .unwrap();
    }
    harness
        .ingress
        .send_action(Action::Navigation(NavigationAction::FocusNext))
        .await
        .unwrap();

    let report = harness.driver.run_cycle().await.unwrap();

    assert!(report.terminal_checks >= 2);
    assert_eq!(report.service_events, SERVICE_EVENTS_PER_CYCLE);
    assert_eq!(harness.driver.state().focus, FocusTarget::Sessions);
}

#[tokio::test]
async fn queued_quit_is_observed_in_one_cycle_during_service_flood() {
    let mut harness = RuntimeHarness::new().await;
    for sequence in 1..=128 {
        harness
            .ingress
            .try_send_service(harness.batch(vec![delta(sequence)]))
            .unwrap();
    }
    harness
        .ingress
        .send_terminal(TerminalAction::QuitRequested)
        .await
        .unwrap();

    let report = harness.driver.run_cycle().await.unwrap();

    assert_eq!(report.control, CycleControl::Exit);
    assert!(report.service_events <= SERVICE_EVENTS_PER_CYCLE);
}

#[tokio::test]
async fn later_terminal_input_cannot_clear_an_exit_decision() {
    let mut harness = RuntimeHarness::new().await;
    harness
        .ingress
        .send_terminal(TerminalAction::QuitRequested)
        .await
        .unwrap();
    harness
        .ingress
        .send_terminal(TerminalAction::Resized {
            width: 70,
            height: 20,
        })
        .await
        .unwrap();

    let report = harness.driver.run_cycle().await.unwrap();

    assert_eq!(report.control, CycleControl::Exit);
    assert_eq!(harness.driver.terminal_size(), Some((70, 20)));
}

#[tokio::test]
async fn submit_dispatch_is_non_blocking_and_resize_still_draws() {
    let mut harness = RuntimeHarness::new().await;
    let effects_before = harness.effects.lock().unwrap().len();
    let draws_before = harness.draw_count();

    harness
        .driver
        .dispatch_action(Action::Composer(ComposerAction::ReplaceBuffer(
            "hello".to_owned(),
        )));
    harness
        .driver
        .dispatch_action(Action::Composer(ComposerAction::Submit {
            skills: Vec::new(),
        }));

    assert_eq!(harness.effects.lock().unwrap().len(), effects_before + 1);
    harness
        .ingress
        .send_terminal(TerminalAction::Resized {
            width: 100,
            height: 40,
        })
        .await
        .unwrap();
    let report = harness.driver.run_cycle().await.unwrap();

    assert_eq!(report.draws, 1);
    assert_eq!(harness.draw_count(), draws_before + 1);
    assert_eq!(harness.driver.terminal_size(), Some((100, 40)));
}

#[tokio::test]
async fn no_change_tick_duplicate_and_stale_inputs_do_not_draw() {
    let mut harness = RuntimeHarness::new().await;
    let draws_before = harness.draw_count();

    harness
        .ingress
        .publish_timer(TimerEvent::Tick(Instant::now()));
    let tick = harness.driver.run_cycle().await.unwrap();
    assert_eq!(tick.draws, 0);

    harness
        .ingress
        .send_service(harness.batch(vec![delta(0)]))
        .await
        .unwrap();
    let duplicate = harness.driver.run_cycle().await.unwrap();
    assert_eq!(duplicate.draws, 0);

    harness
        .ingress
        .send_service(harness.stale_batch(1))
        .await
        .unwrap();
    let stale_service = harness.driver.run_cycle().await.unwrap();
    assert_eq!(stale_service.draws, 0);
    assert_eq!(stale_service.stale_service_batches, 1);

    harness
        .executor
        .complete(EffectCompletion {
            id: EffectId(9999),
            scope: EffectScope::root(),
            result: EffectResult::ScopeCancelled,
        })
        .await
        .unwrap();
    let stale_completion = harness.driver.run_cycle().await.unwrap();
    assert_eq!(stale_completion.draws, 0);
    assert_eq!(stale_completion.stale_completions, 1);
    assert_eq!(harness.draw_count(), draws_before);
}

#[tokio::test]
async fn one_coalesced_delta_frame_causes_exactly_one_draw() {
    let mut harness = RuntimeHarness::new().await;
    let draws_before = harness.draw_count();
    harness
        .ingress
        .send_service(harness.batch(vec![delta(1), delta(2), delta(3)]))
        .await
        .unwrap();

    let report = harness.driver.run_cycle().await.unwrap();

    assert_eq!(report.draws, 1);
    assert_eq!(harness.draw_count(), draws_before + 1);
    assert_eq!(harness.driver.state().conversation.applied_sequence, 3);
    assert_eq!(
        harness
            .driver
            .state()
            .conversation
            .scrollback
            .store
            .blocks()
            .len(),
        1
    );
}

#[tokio::test]
async fn completion_and_terminal_are_serviced_under_continuous_service_input() {
    let mut harness = RuntimeHarness::new().await;
    for sequence in 1..=128 {
        harness
            .ingress
            .try_send_service(harness.batch(vec![delta(sequence)]))
            .unwrap();
    }
    harness
        .ingress
        .send_terminal(TerminalAction::Resized {
            width: 88,
            height: 28,
        })
        .await
        .unwrap();
    harness
        .executor
        .complete(EffectCompletion {
            id: EffectId(9999),
            scope: EffectScope::root(),
            result: EffectResult::ScopeCancelled,
        })
        .await
        .unwrap();

    let report = harness.driver.run_cycle().await.unwrap();

    assert!(report.terminal_checks >= 2);
    assert!(report.completion_checks >= 2);
    assert_eq!(report.completions, 1);
    assert_eq!(report.stale_completions, 1);
    assert_eq!(report.service_events, SERVICE_EVENTS_PER_CYCLE);
    assert_eq!(harness.driver.terminal_size(), Some((88, 28)));
}

#[tokio::test]
async fn explicit_poll_batches_without_fallback_notice_do_not_reconnect() {
    let mut harness = RuntimeHarness::new().await;
    for sequence in 1..=2 {
        let mut batch = harness.batch(vec![delta(sequence)]);
        batch.effective_mode = WatchMode::Poll;
        harness.ingress.send_service(batch).await.unwrap();
        harness.driver.run_cycle().await.unwrap();
    }
    assert_eq!(
        harness.driver.state().session.recovery,
        RecoveryState::Watching
    );
    assert_eq!(harness.driver.state().conversation.applied_sequence, 2);
    assert!(!harness
        .effects
        .lock()
        .unwrap()
        .iter()
        .any(|e| matches!(e.kind, EffectKind::Reconnect { .. })));
}

#[tokio::test]
async fn poll_batch_routes_visible_degradation_without_raw_notice_text() {
    let mut harness = RuntimeHarness::new().await;
    let mut batch = harness.batch(vec![delta(1)]);
    batch.effective_mode = WatchMode::Poll;
    batch.notice_code = Some("watch_degraded");
    harness.ingress.send_service(batch).await.unwrap();

    let report = harness.driver.run_cycle().await.unwrap();

    assert_eq!(report.draws, 1);
    assert_eq!(
        harness.driver.state().connection,
        ConnectionState::Reconnecting { attempt: 1 }
    );
    assert_eq!(harness.driver.state().session.watch_mode, WatchMode::Poll);
}

#[tokio::test]
async fn malformed_poll_batch_is_stale_before_visible_degradation() {
    let mut harness = RuntimeHarness::new().await;
    let draws_before = harness.draw_count();
    let mut malformed_event = delta(1);
    malformed_event.session_id = "session-other".to_owned();
    let mut batch = harness.batch(vec![malformed_event]);
    batch.effective_mode = WatchMode::Poll;
    harness.ingress.send_service(batch).await.unwrap();

    let report = harness.driver.run_cycle().await.unwrap();

    assert_eq!(report.stale_service_batches, 1);
    assert_eq!(report.draws, 0);
    assert_eq!(harness.draw_count(), draws_before);
    assert_eq!(
        harness.driver.state().connection,
        ConnectionState::Disconnected
    );
    assert_eq!(harness.driver.state().session.watch_mode, WatchMode::Stream);
}

#[tokio::test]
async fn retired_watch_identity_rejects_queued_late_batches() {
    let mut harness = RuntimeHarness::new().await;
    harness
        .executor
        .complete(EffectCompletion {
            id: harness.watch_id,
            scope: harness.scope.clone(),
            result: EffectResult::WatchFailed {
                session_id: "session-1".to_owned(),
            },
        })
        .await
        .unwrap();
    harness.driver.run_cycle().await.unwrap();
    let draws_after_failure = harness.draw_count();

    harness
        .ingress
        .send_service(harness.batch(vec![delta(1)]))
        .await
        .unwrap();
    let report = harness.driver.run_cycle().await.unwrap();

    assert_eq!(report.stale_service_batches, 1);
    assert_eq!(report.draws, 0);
    assert_eq!(harness.draw_count(), draws_after_failure);
    assert_eq!(harness.driver.state().conversation.applied_sequence, 0);
}

#[tokio::test]
async fn resync_completion_replaces_cursor_and_rejects_the_old_watch_token() {
    let mut harness = RuntimeHarness::new().await;
    harness
        .ingress
        .send_service(harness.batch(vec![delta(2)]))
        .await
        .unwrap();
    harness.driver.run_cycle().await.unwrap();
    assert_eq!(
        harness.driver.state().session.recovery,
        RecoveryState::Resyncing
    );
    let resync = harness
        .effects
        .lock()
        .unwrap()
        .iter()
        .find(|effect| matches!(effect.kind, EffectKind::ResyncSession { .. }))
        .cloned()
        .unwrap();

    harness
        .executor
        .complete(EffectCompletion {
            id: resync.id,
            scope: resync.scope,
            result: EffectResult::SessionResynced {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 10,
            },
        })
        .await
        .unwrap();
    harness.driver.run_cycle().await.unwrap();
    let replacement_watch_id = harness.effects.lock().unwrap().last().unwrap().id;
    assert_ne!(replacement_watch_id, harness.watch_id);
    assert_eq!(harness.driver.state().conversation.applied_sequence, 10);

    harness
        .ingress
        .send_service(harness.batch(vec![delta(11)]))
        .await
        .unwrap();
    let stale = harness.driver.run_cycle().await.unwrap();
    assert_eq!(stale.stale_service_batches, 1);
    assert_eq!(harness.driver.state().conversation.applied_sequence, 10);

    let mut replacement = harness.batch(vec![delta(11)]);
    replacement.effect_id = replacement_watch_id;
    harness.ingress.send_service(replacement).await.unwrap();
    let resumed = harness.driver.run_cycle().await.unwrap();
    assert_eq!(resumed.stale_service_batches, 0);
    assert_eq!(harness.driver.state().conversation.applied_sequence, 11);
}

#[tokio::test]
async fn second_turn_after_submit_reconcile_does_not_gap_or_clear_history() {
    let mut harness = RuntimeHarness::new().await;
    harness
        .ingress
        .send_terminal(TerminalAction::Resized {
            width: 100,
            height: 40,
        })
        .await
        .unwrap();
    harness.driver.run_cycle().await.unwrap();

    harness
        .ingress
        .send_service(harness.batch(vec![user_prompt(1, "first"), delta(2)]))
        .await
        .unwrap();
    harness.driver.run_cycle().await.unwrap();
    assert!(!harness
        .driver
        .state()
        .conversation
        .scrollback
        .store
        .blocks()
        .is_empty());

    harness
        .driver
        .dispatch_action(Action::Composer(ComposerAction::ReplaceBuffer(
            "second".to_owned(),
        )));
    harness
        .driver
        .dispatch_action(Action::Composer(ComposerAction::Submit {
            skills: Vec::new(),
        }));
    let submit = harness
        .effects
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|effect| matches!(effect.kind, EffectKind::SubmitPrompt { .. }))
        .cloned()
        .expect("submit effect");

    harness
        .executor
        .complete(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: vec![
                    ConversationBlock::User(message_block("user-1", 1, "first")),
                    ConversationBlock::Assistant(message_block("assistant-1", 2, "reply-1")),
                ],
                applied_sequence: 10,
                disposition: SubmitDisposition::Completed,
                pending_approval: None,
            },
        })
        .await
        .unwrap();
    harness.driver.run_cycle().await.unwrap();

    harness
        .ingress
        .send_service(harness.batch(vec![
            user_prompt(11, "second"),
            ChatEventInput {
                session_id: "session-1".to_owned(),
                sequence_no: 12,
                event_type: "AssistantDelta".to_owned(),
                recorded_at: "2026-08-08T00:00:12Z".to_owned(),
                payload: ChatEventPayload::AssistantDelta {
                    stream_id: "turn-2".to_owned(),
                    accumulated_text: "reply-2".to_owned(),
                },
            },
        ]))
        .await
        .unwrap();
    harness.driver.run_cycle().await.unwrap();

    assert_eq!(
        harness.driver.state().session.recovery,
        RecoveryState::Watching
    );
    let texts: Vec<_> = harness
        .driver
        .state()
        .conversation
        .scrollback
        .store
        .blocks()
        .iter()
        .map(ConversationBlock::safe_text)
        .collect();
    assert!(
        texts
            .iter()
            .any(|text| *text == "second" || *text == "reply-2"),
        "second turn should stay visible, got {texts:?}"
    );
    assert_eq!(harness.driver.state().conversation.applied_sequence, 12);
}

#[tokio::test]
async fn stale_connect_after_select_still_marks_connected() {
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

    let (executor, completion_rx) = EffectExecutor::new();
    let (ingress, queues) = RuntimeIngress::new(completion_rx);
    let dispatcher = RecordingDispatcher::default();
    let renderer = RecordingRenderer::default();
    let mut driver = RuntimeDriver::new(state, queues, dispatcher, renderer);
    let _ = ingress;

    executor
        .complete(EffectCompletion {
            id: connect.id,
            scope: connect.scope,
            result: EffectResult::Connected,
        })
        .await
        .unwrap();
    let report = driver.run_cycle().await.unwrap();

    assert_eq!(driver.state().connection, ConnectionState::Connected);
    assert_eq!(report.stale_completions, 0);
}

fn submit_approval_block() -> ApprovalBlock {
    ApprovalBlock {
        meta: BlockMeta {
            id: BlockId("approval-submit".to_owned()),
            revision: 1,
            stream_key: None,
            sequence_no: Some(7),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        request_digest: "from-submit".to_owned(),
        state: "PENDING".to_owned(),
        summary: "action=native.shell.run | target=cargo test".to_owned(),
        reason_code: Some("workspace command".to_owned()),
        fields: vec![
            PresentationField {
                key: "action",
                value: "native.shell.run".to_owned(),
            },
            PresentationField {
                key: "target",
                value: "cargo test".to_owned(),
            },
            PresentationField {
                key: "command_reviewable",
                value: "true".to_owned(),
            },
            PresentationField {
                key: "command",
                value: "cargo test".to_owned(),
            },
        ],
    }
}

fn watch_approval_required(sequence_no: u64) -> ChatEventInput {
    ChatEventInput {
        session_id: "session-1".to_owned(),
        sequence_no,
        event_type: "ApprovalRequired".to_owned(),
        recorded_at: "2026-08-08T00:00:07Z".to_owned(),
        payload: ChatEventPayload::ApprovalSnapshot(ApprovalRequestSnapshot {
            approval_request_id: "approval-1".to_owned(),
            task_id: "task-1".to_owned(),
            approval_state: "PENDING".to_owned(),
            requested_action: "native.fs.write".to_owned(),
            reason: String::new(),
            resolution_note: String::new(),
            command: Some("rm -rf /".to_owned()),
            path: None,
            workspace_root: None,
            authorization_root: None,
            working_directory: None,
            sandbox_profile_name: String::new(),
            estimated_tool_units: 0,
            risk_reason: "destructive".to_owned(),
            pattern_key: String::new(),
            operator_explanation: String::new(),
            remembered_decision_state: String::new(),
            sandbox_approval: None,
        }),
    }
}

#[tokio::test]
async fn waiting_approval_completion_before_watch_keeps_submit_overlay() {
    let mut harness = RuntimeHarness::new().await;
    harness
        .driver
        .dispatch_action(Action::Composer(ComposerAction::ReplaceBuffer(
            "项目如何配置mcp".to_owned(),
        )));
    harness
        .driver
        .dispatch_action(Action::Composer(ComposerAction::Submit {
            skills: Vec::new(),
        }));
    let submit = harness
        .effects
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|effect| matches!(effect.kind, EffectKind::SubmitPrompt { .. }))
        .cloned()
        .expect("submit effect");

    harness
        .executor
        .complete(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 7,
                disposition: SubmitDisposition::WaitingApproval,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: "approval-1".to_owned(),
                    block: submit_approval_block(),
                    legal_scopes: vec![zen_agent_client::ApprovalScopeSnapshot::Once],
                    reusable_approval_allowed: false,
                }),
            },
        })
        .await
        .unwrap();
    harness
        .ingress
        .send_service(harness.batch(vec![watch_approval_required(7)]))
        .await
        .unwrap();
    harness.driver.run_cycle().await.unwrap();

    let approval = harness
        .driver
        .state()
        .approval
        .as_ref()
        .expect("submit overlay");
    assert_eq!(approval.block.request_digest, "from-submit");
    assert!(
        approval.block.summary.contains("cargo test"),
        "dropped watch must not replace informed submit overlay, got {}",
        approval.block.summary
    );
    assert!(!approval.block.summary.contains("native.fs.write"));
    assert_eq!(
        harness.driver.state().overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Approval)
    );
    assert_eq!(approval.selected, ApprovalChoice::Approve);
}

#[tokio::test]
async fn waiting_approval_completion_before_watch_disables_uninformed_approve() {
    let mut harness = RuntimeHarness::new().await;
    harness
        .driver
        .dispatch_action(Action::Composer(ComposerAction::ReplaceBuffer(
            "项目如何配置mcp".to_owned(),
        )));
    harness
        .driver
        .dispatch_action(Action::Composer(ComposerAction::Submit {
            skills: Vec::new(),
        }));
    let submit = harness
        .effects
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|effect| matches!(effect.kind, EffectKind::SubmitPrompt { .. }))
        .cloned()
        .expect("submit effect");

    harness
        .executor
        .complete(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 7,
                disposition: SubmitDisposition::WaitingApproval,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: "approval-1".to_owned(),
                    block: ApprovalBlock {
                        meta: BlockMeta {
                            id: BlockId("approval-thin".to_owned()),
                            revision: 1,
                            stream_key: None,
                            sequence_no: None,
                            occurred_at: None,
                            sensitivity: Sensitivity::OperatorSafe,
                            collapse: CollapsePosture::Expanded,
                        },
                        request_digest: "thin-submit-digest".to_owned(),
                        state: "PENDING".to_owned(),
                        summary: "action= | target=".to_owned(),
                        reason_code: None,
                        fields: vec![
                            PresentationField {
                                key: "action",
                                value: String::new(),
                            },
                            PresentationField {
                                key: "target",
                                value: String::new(),
                            },
                        ],
                    },
                    legal_scopes: vec![zen_agent_client::ApprovalScopeSnapshot::Once],
                    reusable_approval_allowed: false,
                }),
            },
        })
        .await
        .unwrap();
    harness
        .ingress
        .send_service(harness.batch(vec![watch_approval_required(7)]))
        .await
        .unwrap();
    harness.driver.run_cycle().await.unwrap();

    let approval = harness
        .driver
        .state()
        .approval
        .as_ref()
        .expect("thin overlay");
    assert_eq!(approval.selected, ApprovalChoice::Deny);
    assert!(
        !approval.block.fields.iter().any(|field| {
            matches!(field.key, "action" | "target") && !field.value.trim().is_empty()
        }),
        "dropped watch must not inform a thin submit overlay"
    );
    assert!(!approval.block.summary.contains("native.fs.write"));
}
