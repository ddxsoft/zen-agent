use std::time::{Duration, Instant};

use tokio::sync::mpsc::error::TrySendError;
use zen_agent_presentation::{ChatEventInput, ChatEventPayload};
use zen_agent_tui_app::app::{Action, NavigationAction, TerminalAction, WatchMode};
use zen_agent_tui_app::effect::{
    EffectCompletion, EffectExecutor, EffectId, EffectResult, EffectScope,
    COMPLETION_CHANNEL_CAPACITY,
};
use zen_agent_tui_app::runtime::{
    RuntimeIngress, RuntimeInput, ScopedServiceBatch, TimerEvent, SERVICE_QUEUE_CAPACITY,
    TERMINAL_QUEUE_CAPACITY, TIMER_QUEUE_CAPACITY,
};

fn completion(id: u64) -> EffectCompletion {
    EffectCompletion {
        id: EffectId(id),
        scope: EffectScope::root(),
        result: EffectResult::ScopeCancelled,
    }
}

#[test]
fn semantic_actions_and_terminal_lifecycle_share_one_bounded_queue() {
    let (_executor, completion_rx) = EffectExecutor::new();
    let (ingress, _queues) = RuntimeIngress::new(completion_rx);

    for index in 0..TERMINAL_QUEUE_CAPACITY {
        if index % 2 == 0 {
            ingress
                .try_send_terminal(TerminalAction::Resized {
                    width: index as u16,
                    height: 20,
                })
                .expect("mixed terminal lifecycle input must fit");
        } else {
            ingress
                .try_send_action(Action::Navigation(NavigationAction::FocusNext))
                .expect("mixed semantic input must fit");
        }
    }

    assert!(matches!(
        ingress.try_send_action(Action::Navigation(NavigationAction::FocusPrevious)),
        Err(TrySendError::Full(RuntimeInput::Action(
            Action::Navigation(NavigationAction::FocusPrevious)
        )))
    ));
}

fn safe_event(sequence_no: u64) -> ChatEventInput {
    ChatEventInput {
        session_id: "session-1".to_owned(),
        sequence_no,
        event_type: "AssistantTurnCompleted".to_owned(),
        recorded_at: format!("2026-08-08T00:00:{sequence_no:02}Z"),
        payload: ChatEventPayload::TurnCompleted,
    }
}

fn service_batch() -> ScopedServiceBatch {
    ScopedServiceBatch {
        effect_id: EffectId(7),
        scope: EffectScope {
            generation: 3,
            session_id: Some("session-1".to_owned()),
        },
        session_id: "session-1".to_owned(),
        effective_mode: WatchMode::Poll,
        notice_code: Some("watch_degraded"),
        events: vec![safe_event(4), safe_event(5)],
    }
}

#[test]
fn runtime_queue_capacities_are_exact_and_never_unbounded() {
    assert_eq!(TERMINAL_QUEUE_CAPACITY, 128);
    assert_eq!(SERVICE_QUEUE_CAPACITY, 1024);
    assert_eq!(COMPLETION_CHANNEL_CAPACITY, 128);
    assert_eq!(TIMER_QUEUE_CAPACITY, 1);
}

#[test]
fn scoped_service_batch_carries_identity_mode_notice_and_ordered_safe_events() {
    let batch = service_batch();

    assert_eq!(batch.effect_id, EffectId(7));
    assert_eq!(batch.scope.generation, 3);
    assert_eq!(batch.scope.session_id.as_deref(), Some("session-1"));
    assert_eq!(batch.session_id, "session-1");
    assert_eq!(batch.effective_mode, WatchMode::Poll);
    assert_eq!(batch.notice_code, Some("watch_degraded"));
    assert_eq!(
        batch
            .events
            .iter()
            .map(|event| event.sequence_no)
            .collect::<Vec<_>>(),
        vec![4, 5]
    );
}

#[tokio::test]
async fn terminal_queue_is_bounded_and_async_send_backpressures() {
    let (_executor, completion_rx) = EffectExecutor::new();
    let (ingress, mut queues) = RuntimeIngress::new(completion_rx);

    for _ in 0..TERMINAL_QUEUE_CAPACITY {
        ingress
            .try_send_terminal(TerminalAction::QuitRequested)
            .expect("the first 128 terminal actions must fit");
    }
    assert!(matches!(
        ingress.try_send_terminal(TerminalAction::QuitRequested),
        Err(TrySendError::Full(TerminalAction::QuitRequested))
    ));

    let waiting_ingress = ingress.clone();
    let waiting = tokio::spawn(async move {
        waiting_ingress
            .send_terminal(TerminalAction::Resized {
                width: 90,
                height: 30,
            })
            .await
    });
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());

    queues
        .terminal_rx
        .recv()
        .await
        .expect("one slot must drain");
    waiting
        .await
        .expect("terminal sender task must join")
        .expect("backpressured terminal send must finish");
}

#[tokio::test]
async fn service_queue_is_bounded_and_async_send_backpressures() {
    let (_executor, completion_rx) = EffectExecutor::new();
    let (ingress, mut queues) = RuntimeIngress::new(completion_rx);
    let batch = service_batch();

    for _ in 0..SERVICE_QUEUE_CAPACITY {
        ingress
            .try_send_service(batch.clone())
            .expect("the first 1024 service batches must fit");
    }
    assert!(matches!(
        ingress.try_send_service(batch.clone()),
        Err(TrySendError::Full(_))
    ));

    let waiting_ingress = ingress.clone();
    let waiting = tokio::spawn(async move { waiting_ingress.send_service(batch).await });
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());

    queues.service_rx.recv().await.expect("one slot must drain");
    waiting
        .await
        .expect("service sender task must join")
        .expect("backpressured service send must finish");
}

#[tokio::test]
async fn completion_queue_is_reused_and_async_completion_backpressures() {
    let (executor, completion_rx) = EffectExecutor::new();
    let (_ingress, mut queues) = RuntimeIngress::new(completion_rx);

    for id in 1..=COMPLETION_CHANNEL_CAPACITY as u64 {
        executor
            .try_complete(completion(id))
            .expect("the first 128 completions must fit");
    }
    assert!(matches!(
        executor.try_complete(completion(129)),
        Err(TrySendError::Full(_))
    ));

    let waiting_executor = executor.clone();
    let waiting = tokio::spawn(async move { waiting_executor.complete(completion(130)).await });
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());

    queues
        .completion_rx
        .recv()
        .await
        .expect("one slot must drain");
    waiting
        .await
        .expect("completion sender task must join")
        .expect("backpressured completion send must finish");
}

#[test]
fn timer_publish_replaces_an_unread_tick_with_the_latest_value() {
    let (_executor, completion_rx) = EffectExecutor::new();
    let (ingress, mut queues) = RuntimeIngress::new(completion_rx);
    let first = Instant::now();
    let second = first + Duration::from_millis(16);

    assert_eq!(ingress.publish_timer(TimerEvent::Tick(first)), None);
    assert_eq!(
        ingress.publish_timer(TimerEvent::Tick(second)),
        Some(TimerEvent::Tick(first))
    );
    assert_eq!(
        *queues.timer_rx.borrow_and_update(),
        Some(TimerEvent::Tick(second))
    );
}
