use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use zen_agent_presentation::{ChatEventInput, ChatEventPayload};
use zen_agent_tui_app::app::{
    AppState, OverlayKind, SessionSummary, SubmissionState, TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectExecutor, EffectId, EffectKind, EffectResult,
};
use zen_agent_tui_app::preview::{
    dispatch_preview_bootstrap, map_terminal_event, PreviewConfig, PreviewEventMode,
};
use zen_agent_tui_app::runtime::{
    CycleControl, EffectDispatcher, RuntimeDriver, RuntimeIngress, RuntimeInput, RuntimeRenderer,
    ScopedServiceBatch,
};

#[derive(Clone, Default)]
struct RecordingDispatcher(Arc<Mutex<Vec<Effect>>>);

impl EffectDispatcher for RecordingDispatcher {
    fn dispatch(&mut self, effect: Effect) {
        self.0.lock().unwrap().push(effect);
    }
}

#[derive(Clone, Default)]
struct ValidatingRenderer(Arc<Mutex<Vec<String>>>);

impl RuntimeRenderer for ValidatingRenderer {
    type Error = Infallible;

    fn draw(&mut self, state: &AppState) -> Result<(), Self::Error> {
        state
            .validate()
            .expect("every rendered state must validate");
        self.0.lock().unwrap().push(format!("{state:?}"));
        Ok(())
    }
}

async fn send_event(ingress: &RuntimeIngress, event: Event) {
    match map_terminal_event(event).expect("fixture event should map") {
        RuntimeInput::Terminal(action) => ingress.send_terminal(action).await.unwrap(),
        RuntimeInput::Action(action) => ingress.send_action(action).await.unwrap(),
    }
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
    Event::Key(KeyEvent::new(code, modifiers))
}

fn latest_effect(
    effects: &Arc<Mutex<Vec<Effect>>>,
    predicate: impl Fn(&EffectKind) -> bool,
) -> Effect {
    effects
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|effect| predicate(&effect.kind))
        .expect("expected effect")
        .clone()
}

#[tokio::test]
async fn semantic_preview_interaction_runs_through_bounded_runtime_ingress() {
    let (executor, completion_rx) = EffectExecutor::new();
    let (ingress, queues) = RuntimeIngress::new(completion_rx);
    let dispatcher = RecordingDispatcher::default();
    let effects = dispatcher.0.clone();
    let renderer = ValidatingRenderer::default();
    let draws = renderer.0.clone();
    let mut driver = RuntimeDriver::new(AppState::default(), queues, dispatcher, renderer);
    let config = PreviewConfig {
        endpoint: "http://operator:raw-secret@fixture.invalid/private?token=raw-secret#fragment"
            .to_owned(),
        session_id: None,
        skill_names: Vec::new(),
        event_mode: PreviewEventMode::Stream,
    };

    dispatch_preview_bootstrap(&mut driver, &config);
    let list = latest_effect(&effects, |kind| matches!(kind, EffectKind::ListSessions));
    executor
        .complete(EffectCompletion {
            id: list.id,
            scope: list.scope,
            result: EffectResult::SessionsListed(vec![
                SessionSummary {
                    session_id: "session-1".to_owned(),
                    title: "One".to_owned(),
                },
                SessionSummary {
                    session_id: "session-2".to_owned(),
                    title: "Two".to_owned(),
                },
            ]),
        })
        .await
        .unwrap();
    driver.run_cycle().await.unwrap();

    send_event(&ingress, key(KeyCode::Char('e'), KeyModifiers::CONTROL)).await;
    driver.run_cycle().await.unwrap();
    assert_eq!(
        driver.state().overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Sessions)
    );
    send_event(&ingress, key(KeyCode::Down, KeyModifiers::NONE)).await;
    driver.run_cycle().await.unwrap();
    send_event(&ingress, key(KeyCode::Enter, KeyModifiers::NONE)).await;
    driver.run_cycle().await.unwrap();
    assert_eq!(
        driver.state().session.selected_session_id.as_deref(),
        Some("session-2")
    );
    send_event(&ingress, key(KeyCode::Esc, KeyModifiers::NONE)).await;
    driver.run_cycle().await.unwrap();
    assert!(driver.state().overlay.is_none());

    let load = latest_effect(
        &effects,
        |kind| matches!(kind, EffectKind::LoadSession { session_id } if session_id == "session-2"),
    );
    executor
        .complete(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-2".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: None,
            },
        })
        .await
        .unwrap();
    driver.run_cycle().await.unwrap();
    let watch = latest_effect(&effects, |kind| {
        matches!(kind, EffectKind::WatchEvents { .. })
    });

    for character in "hello".chars() {
        send_event(&ingress, key(KeyCode::Char(character), KeyModifiers::NONE)).await;
        driver.run_cycle().await.unwrap();
    }
    send_event(&ingress, key(KeyCode::Enter, KeyModifiers::ALT)).await;
    driver.run_cycle().await.unwrap();
    for character in "world".chars() {
        send_event(&ingress, key(KeyCode::Char(character), KeyModifiers::NONE)).await;
        driver.run_cycle().await.unwrap();
    }
    send_event(&ingress, key(KeyCode::Enter, KeyModifiers::NONE)).await;
    driver.run_cycle().await.unwrap();
    assert!(matches!(
        driver.state().composer.submission,
        SubmissionState::Pending { .. }
    ));
    let submit = latest_effect(
        &effects,
        |kind| matches!(kind, EffectKind::SubmitPrompt { text, .. } if text == "hello\nworld"),
    );

    ingress
        .send_service(ScopedServiceBatch {
            effect_id: watch.id,
            scope: watch.scope.clone(),
            session_id: "session-2".to_owned(),
            effective_mode: WatchMode::Stream,
            notice_code: None,
            events: vec![ChatEventInput {
                session_id: "session-2".to_owned(),
                sequence_no: 1,
                event_type: "AssistantDelta".to_owned(),
                recorded_at: "2026-08-08T00:00:01Z".to_owned(),
                payload: ChatEventPayload::AssistantDelta {
                    stream_id: "turn-1".to_owned(),
                    accumulated_text: "safe answer".to_owned(),
                },
            }],
        })
        .await
        .unwrap();
    send_event(&ingress, key(KeyCode::PageUp, KeyModifiers::NONE)).await;
    send_event(&ingress, Event::Resize(90, 24)).await;
    driver.run_cycle().await.unwrap();
    assert_eq!(driver.terminal_size(), Some((90, 24)));
    assert_eq!(driver.state().conversation.applied_sequence, 1);

    send_event(&ingress, key(KeyCode::Char('c'), KeyModifiers::CONTROL)).await;
    driver.run_cycle().await.unwrap();
    let interrupts = effects
        .lock()
        .unwrap()
        .iter()
        .filter(|effect| matches!(effect.kind, EffectKind::InterruptSession { .. }))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(interrupts.len(), 1);
    let interrupt = interrupts[0].clone();
    executor
        .complete(EffectCompletion {
            id: interrupt.id,
            scope: interrupt.scope,
            result: EffectResult::Interrupted {
                session_id: "session-2".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 1,
            },
        })
        .await
        .unwrap();
    driver.run_cycle().await.unwrap();
    assert_eq!(driver.state().composer.submission, SubmissionState::Idle);
    assert!(!driver.state().composer.interrupt_pending);
    assert!(driver.state().validate().is_ok());
    assert!(driver.state().conversation.pending_user.is_none());
    assert!(matches!(submit.kind, EffectKind::SubmitPrompt { .. }));

    send_event(&ingress, key(KeyCode::F(1), KeyModifiers::NONE)).await;
    driver.run_cycle().await.unwrap();
    assert_eq!(
        driver.state().overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Help)
    );
    send_event(&ingress, key(KeyCode::Esc, KeyModifiers::NONE)).await;
    driver.run_cycle().await.unwrap();
    assert!(driver.state().overlay.is_none());

    send_event(&ingress, key(KeyCode::Char('q'), KeyModifiers::CONTROL)).await;
    assert_eq!(
        driver.run_cycle().await.unwrap().control,
        CycleControl::Exit
    );
    assert!(draws
        .lock()
        .unwrap()
        .iter()
        .all(|draw| !draw.contains("raw-secret")));
    assert_eq!(
        map_terminal_event(Event::Resize(1, 2)),
        Some(RuntimeInput::Terminal(TerminalAction::Resized {
            width: 1,
            height: 2
        }))
    );
    assert_ne!(submit.id, EffectId(0));
}
