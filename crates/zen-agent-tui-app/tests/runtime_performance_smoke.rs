use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::error::TrySendError;
use zen_agent_presentation::{ChatEventInput, ChatEventPayload};
use zen_agent_tui_app::app::{
    reduce, Action, AppState, DirtyRegions, RecoveryState, SessionAction, TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectExecutor, EffectFailureCode, EffectId, EffectKind,
    EffectResult, EffectScope, COMPLETION_CHANNEL_CAPACITY,
};
use zen_agent_tui_app::runtime::{
    CycleControl, EffectDispatcher, RuntimeDriver, RuntimeIngress, RuntimeRenderer,
    ScopedServiceBatch, TimerEvent, SERVICE_EVENTS_PER_CYCLE, SERVICE_QUEUE_CAPACITY,
    TERMINAL_QUEUE_CAPACITY, TIMER_QUEUE_CAPACITY,
};

const DEADLINE: Duration = Duration::from_secs(5);

type DrawInstants = Arc<Mutex<Vec<Instant>>>;

#[derive(Clone, Default)]
struct NoIoDispatcher {
    effects: Arc<Mutex<Vec<Effect>>>,
}

impl EffectDispatcher for NoIoDispatcher {
    fn dispatch(&mut self, effect: Effect) {
        self.effects.lock().expect("effects lock").push(effect);
    }
}

#[derive(Clone, Default)]
struct CountingRenderer {
    draws: DrawInstants,
}

impl RuntimeRenderer for CountingRenderer {
    type Error = Infallible;

    fn draw(&mut self, _state: &AppState) -> Result<(), Self::Error> {
        self.draws.lock().expect("draws lock").push(Instant::now());
        Ok(())
    }
}

struct PerfHarness {
    driver: RuntimeDriver<NoIoDispatcher, CountingRenderer>,
    ingress: RuntimeIngress,
    executor: EffectExecutor,
    effects: Arc<Mutex<Vec<Effect>>>,
    draws: DrawInstants,
    scope: EffectScope,
    watch_id: EffectId,
    session_id: String,
}

impl PerfHarness {
    async fn with_session(session_id: &str) -> Self {
        let started = Instant::now();
        let mut state = AppState::default();
        let selection = reduce(
            &mut state,
            Action::Session(SessionAction::Select(session_id.to_owned())),
        );
        let load = selection.effects[1].clone();
        let scope = state.effect_scope();

        let (executor, completion_rx) = EffectExecutor::new();
        let (ingress, queues) = RuntimeIngress::new(completion_rx);
        let dispatcher = NoIoDispatcher::default();
        let renderer = CountingRenderer::default();
        let effects = dispatcher.effects.clone();
        let draws = renderer.draws.clone();
        let mut driver = RuntimeDriver::new(state, queues, dispatcher, renderer);

        assert_eq!(
            driver.dispatch_action(Action::EffectCompleted(EffectCompletion {
                id: load.id,
                scope: load.scope,
                result: EffectResult::SessionLoaded {
                    session_id: session_id.to_owned(),
                    blocks: Vec::new(),
                    applied_sequence: 0,
                    pending_approval: None,
                },
            })),
            CycleControl::Continue
        );
        let watch_id = latest_watch_id(&effects);
        driver.run_cycle().await.expect("bootstrap cycle");
        assert_eq!(driver.state().dirty, DirtyRegions::NONE);
        assert!(
            started.elapsed() <= DEADLINE,
            "harness bootstrap exceeded five-second ceiling"
        );

        Self {
            driver,
            ingress,
            executor,
            effects,
            draws,
            scope,
            watch_id,
            session_id: session_id.to_owned(),
        }
    }

    async fn new() -> Self {
        Self::with_session("session-1").await
    }

    fn batch(&self, events: Vec<ChatEventInput>) -> ScopedServiceBatch {
        ScopedServiceBatch {
            effect_id: self.watch_id,
            scope: self.scope.clone(),
            session_id: self.session_id.clone(),
            effective_mode: WatchMode::Stream,
            notice_code: None,
            events,
        }
    }

    fn draw_count(&self) -> usize {
        self.draws.lock().expect("draws lock").len()
    }

    fn emit(scenario: &str, fields: &[(&str, String)]) {
        let mut line = format!("M5_PERF scenario={scenario}");
        for (key, value) in fields {
            line.push(' ');
            line.push_str(key);
            line.push('=');
            line.push_str(value);
        }
        println!("{line}");
    }
}

fn latest_watch_id(effects: &Mutex<Vec<Effect>>) -> EffectId {
    effects
        .lock()
        .expect("effects lock")
        .iter()
        .rev()
        .find(|effect| matches!(effect.kind, EffectKind::WatchEvents { .. }))
        .expect("session watch")
        .id
}

fn delta(session_id: &str, sequence_no: u64) -> ChatEventInput {
    ChatEventInput {
        session_id: session_id.to_owned(),
        sequence_no,
        event_type: "AssistantDelta".to_owned(),
        recorded_at: format!("2026-08-08T00:00:{:02}Z", sequence_no % 60),
        payload: ChatEventPayload::AssistantDelta {
            stream_id: "turn-1".to_owned(),
            accumulated_text: format!("text-{sequence_no}"),
        },
    }
}

fn micros(duration: Duration) -> u128 {
    duration.as_micros()
}

#[tokio::test(flavor = "current_thread")]
async fn input_under_flood_is_serviced_in_first_cycle() {
    let mut harness = PerfHarness::new().await;
    for sequence in 1..=SERVICE_QUEUE_CAPACITY as u64 {
        harness
            .ingress
            .try_send_service(harness.batch(vec![delta("session-1", sequence)]))
            .expect("service flood must enqueue");
    }
    harness
        .ingress
        .send_terminal(TerminalAction::QuitRequested)
        .await
        .expect("terminal quit must enqueue");

    let started = Instant::now();
    let report = tokio::time::timeout(DEADLINE, harness.driver.run_cycle())
        .await
        .expect("cycle deadline")
        .expect("cycle ok");
    let elapsed = micros(started.elapsed());

    assert_eq!(report.control, CycleControl::Exit);
    assert_eq!(report.service_events, SERVICE_EVENTS_PER_CYCLE);
    assert!(report.service_events <= SERVICE_EVENTS_PER_CYCLE);
    assert!(report.terminal_checks >= 1);

    PerfHarness::emit(
        "input_under_flood",
        &[
            ("elapsed_us", elapsed.to_string()),
            ("first_cycle_exit", "true".to_owned()),
            ("service_events", report.service_events.to_string()),
            ("service_budget", SERVICE_EVENTS_PER_CYCLE.to_string()),
        ],
    );
}

#[tokio::test(flavor = "current_thread")]
async fn no_change_inputs_do_not_draw() {
    let mut harness = PerfHarness::new().await;
    let draws_before = harness.draw_count();
    let started = Instant::now();

    for _ in 0..1000 {
        assert!(
            started.elapsed() <= DEADLINE,
            "no-change workload exceeded deadline"
        );
        harness
            .ingress
            .publish_timer(TimerEvent::Tick(Instant::now()));
        let tick = harness.driver.run_cycle().await.expect("tick cycle");
        assert_eq!(tick.draws, 0);

        harness
            .ingress
            .send_service(harness.batch(vec![delta("session-1", 0)]))
            .await
            .expect("duplicate delta");
        let duplicate = harness.driver.run_cycle().await.expect("duplicate cycle");
        assert_eq!(duplicate.draws, 0);
    }

    let draw_delta = harness.draw_count() - draws_before;
    assert_eq!(draw_delta, 0);
    PerfHarness::emit(
        "no_change_draws",
        &[
            ("draw_count", draw_delta.to_string()),
            ("ticks", "1000".to_owned()),
            ("elapsed_us", micros(started.elapsed()).to_string()),
        ],
    );
}

#[tokio::test(flavor = "current_thread")]
async fn resize_latency_preserves_valid_geometry() {
    let mut harness = PerfHarness::new().await;
    let mut total_us = 0_u128;
    let mut max_us = 0_u128;
    let mut draws = 0_u64;
    let started = Instant::now();

    for index in 0..1000_u16 {
        assert!(
            started.elapsed() <= DEADLINE,
            "resize workload exceeded deadline"
        );
        let (width, height) = if index % 2 == 0 { (120, 30) } else { (72, 20) };
        harness
            .ingress
            .send_terminal(TerminalAction::Resized { width, height })
            .await
            .expect("resize enqueue");
        let cycle_started = Instant::now();
        let report = harness.driver.run_cycle().await.expect("resize cycle");
        let elapsed = micros(cycle_started.elapsed());
        total_us = total_us.saturating_add(elapsed);
        max_us = max_us.max(elapsed);
        assert_eq!(report.draws, 1);
        draws = draws.saturating_add(report.draws);
        let size = harness.driver.terminal_size().expect("terminal size");
        assert_eq!(size, (width, height));
        assert!(width >= 60 && height >= 10, "geometry must stay valid");
    }

    PerfHarness::emit(
        "resize",
        &[
            ("total_us", total_us.to_string()),
            ("max_us", max_us.to_string()),
            ("draws", draws.to_string()),
            ("count", "1000".to_owned()),
        ],
    );
}

#[tokio::test(flavor = "current_thread")]
async fn session_switch_latency_rejects_retired_scope() {
    let mut harness = PerfHarness::new().await;
    let retired_scope = harness.scope.clone();
    let retired_watch = harness.watch_id;
    let mut total_us = 0_u128;
    let mut max_us = 0_u128;
    let mut stale_batches = 0_u64;
    let mut stale_completions = 0_u64;
    let started = Instant::now();

    for index in 0..100_u64 {
        assert!(
            started.elapsed() <= DEADLINE,
            "session-switch workload exceeded deadline"
        );
        let next_id = format!("session-{}", index + 2);
        let switch_started = Instant::now();
        assert_eq!(
            harness
                .driver
                .dispatch_action(Action::Session(SessionAction::Select(next_id.clone()))),
            CycleControl::Continue
        );
        let load = harness
            .effects
            .lock()
            .expect("effects lock")
            .iter()
            .rev()
            .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
            .cloned()
            .expect("load session effect");
        harness
            .driver
            .dispatch_action(Action::EffectCompleted(EffectCompletion {
                id: load.id,
                scope: load.scope.clone(),
                result: EffectResult::SessionLoaded {
                    session_id: next_id.clone(),
                    blocks: Vec::new(),
                    applied_sequence: 0,
                    pending_approval: None,
                },
            }));
        harness.driver.run_cycle().await.expect("switch cycle");
        let elapsed = micros(switch_started.elapsed());
        total_us = total_us.saturating_add(elapsed);
        max_us = max_us.max(elapsed);

        harness.scope = harness.driver.state().effect_scope();
        harness.watch_id = latest_watch_id(&harness.effects);
        harness.session_id = next_id;

        let mut retired = harness.batch(vec![delta("session-1", 1)]);
        retired.effect_id = retired_watch;
        retired.scope = retired_scope.clone();
        retired.session_id = "session-1".to_owned();
        harness
            .ingress
            .send_service(retired)
            .await
            .expect("retired batch");
        let stale = harness.driver.run_cycle().await.expect("stale cycle");
        stale_batches = stale_batches.saturating_add(stale.stale_service_batches);

        harness
            .executor
            .complete(EffectCompletion {
                id: EffectId(10_000 + index),
                scope: retired_scope.clone(),
                result: EffectResult::ScopeCancelled,
            })
            .await
            .expect("retired completion");
        let stale_completion = harness.driver.run_cycle().await.expect("stale completion");
        stale_completions = stale_completions.saturating_add(stale_completion.stale_completions);
    }

    assert!(stale_batches > 0);
    assert!(stale_completions > 0);
    PerfHarness::emit(
        "session_switch",
        &[
            ("total_us", total_us.to_string()),
            ("max_us", max_us.to_string()),
            ("switches", "100".to_owned()),
            ("stale_batches", stale_batches.to_string()),
            ("stale_completions", stale_completions.to_string()),
        ],
    );
}

#[tokio::test(flavor = "current_thread")]
async fn bounded_queues_report_exact_high_water() {
    let (_executor, completion_rx) = EffectExecutor::new();
    let (ingress, mut queues) = RuntimeIngress::new(completion_rx);

    for index in 0..TERMINAL_QUEUE_CAPACITY {
        ingress
            .try_send_terminal(TerminalAction::Resized {
                width: index as u16,
                height: 24,
            })
            .expect("terminal capacity fill");
    }
    assert!(matches!(
        ingress.try_send_terminal(TerminalAction::QuitRequested),
        Err(TrySendError::Full(_))
    ));
    queues.terminal_rx.recv().await.expect("drain terminal");
    ingress
        .try_send_terminal(TerminalAction::QuitRequested)
        .expect("terminal resumes after drain");

    let sample = ScopedServiceBatch {
        effect_id: EffectId(1),
        scope: EffectScope::root(),
        session_id: "session-1".to_owned(),
        effective_mode: WatchMode::Stream,
        notice_code: None,
        events: vec![delta("session-1", 1)],
    };
    for _ in 0..SERVICE_QUEUE_CAPACITY {
        ingress
            .try_send_service(sample.clone())
            .expect("service capacity fill");
    }
    assert!(matches!(
        ingress.try_send_service(sample.clone()),
        Err(TrySendError::Full(_))
    ));
    queues.service_rx.recv().await.expect("drain service");
    ingress
        .try_send_service(sample)
        .expect("service resumes after drain");

    let (executor, completion_rx) = EffectExecutor::new();
    let (_ingress, mut queues) = RuntimeIngress::new(completion_rx);
    for id in 0..COMPLETION_CHANNEL_CAPACITY as u64 {
        executor
            .try_complete(EffectCompletion {
                id: EffectId(id),
                scope: EffectScope::root(),
                result: EffectResult::ScopeCancelled,
            })
            .expect("completion capacity fill");
    }
    assert!(matches!(
        executor.try_complete(EffectCompletion {
            id: EffectId(COMPLETION_CHANNEL_CAPACITY as u64),
            scope: EffectScope::root(),
            result: EffectResult::ScopeCancelled,
        }),
        Err(TrySendError::Full(_))
    ));
    queues.completion_rx.recv().await.expect("drain completion");
    executor
        .try_complete(EffectCompletion {
            id: EffectId(COMPLETION_CHANNEL_CAPACITY as u64),
            scope: EffectScope::root(),
            result: EffectResult::ScopeCancelled,
        })
        .expect("completion resumes after drain");

    assert_eq!(TERMINAL_QUEUE_CAPACITY, 128);
    assert_eq!(SERVICE_QUEUE_CAPACITY, 1024);
    assert_eq!(COMPLETION_CHANNEL_CAPACITY, 128);
    assert_eq!(TIMER_QUEUE_CAPACITY, 1);

    PerfHarness::emit(
        "queue_high_water",
        &[
            ("terminal_capacity", TERMINAL_QUEUE_CAPACITY.to_string()),
            ("service_capacity", SERVICE_QUEUE_CAPACITY.to_string()),
            (
                "completion_capacity",
                COMPLETION_CHANNEL_CAPACITY.to_string(),
            ),
            ("timer_capacity", TIMER_QUEUE_CAPACITY.to_string()),
            ("full_then_drain_resume", "true".to_owned()),
        ],
    );
}

#[tokio::test(flavor = "current_thread")]
async fn delta_batches_coalesce_without_input_starvation() {
    let mut harness = PerfHarness::new().await;
    let draws_before = harness.draw_count();
    let started = Instant::now();
    let mut accepted = 0_u64;
    let mut batches = 0_u64;

    let mut sequence = 1_u64;
    while sequence <= 4096 {
        assert!(
            started.elapsed() <= DEADLINE,
            "delta coalesce exceeded deadline"
        );
        let end = (sequence + 63).min(4096);
        let events: Vec<_> = (sequence..=end)
            .map(|value| delta("session-1", value))
            .collect();
        let count = events.len() as u64;
        harness
            .ingress
            .try_send_service(harness.batch(events))
            .expect("delta batch enqueue");
        batches += 1;
        accepted += count;
        sequence = end + 1;
    }

    harness
        .ingress
        .send_terminal(TerminalAction::Resized {
            width: 100,
            height: 24,
        })
        .await
        .expect("terminal under coalesce");

    let mut service_seen = 0_usize;
    while harness.driver.state().conversation.applied_sequence < 4096 {
        assert!(
            started.elapsed() <= DEADLINE,
            "delta drain exceeded deadline"
        );
        let report = tokio::time::timeout(
            DEADLINE.saturating_sub(started.elapsed()),
            harness.driver.run_cycle(),
        )
        .await
        .expect("delta drain exceeded deadline")
        .expect("coalesce cycle");
        service_seen = service_seen.saturating_add(report.service_events);
        if report.control == CycleControl::Exit {
            break;
        }
        if report.service_events == 0 && report.draws == 0 && report.terminal_checks > 0 {
            // keep draining while service remains
            if harness.driver.state().conversation.applied_sequence >= 4096 {
                break;
            }
        }
    }
    assert_eq!(harness.driver.terminal_size(), Some((100, 24)));
    assert_eq!(harness.driver.state().conversation.applied_sequence, 4096);
    let draws = harness.draw_count() - draws_before;
    let coalesced = accepted.saturating_sub(draws as u64);

    PerfHarness::emit(
        "delta_coalescing",
        &[
            ("accepted", accepted.to_string()),
            ("batches", batches.to_string()),
            ("coalesced", coalesced.to_string()),
            ("draws", draws.to_string()),
            ("final_cursor", "4096".to_owned()),
            ("service_events_seen", service_seen.to_string()),
            ("elapsed_us", micros(started.elapsed()).to_string()),
        ],
    );
}

#[tokio::test(flavor = "current_thread")]
async fn stale_results_are_counted_without_draw() {
    let mut harness = PerfHarness::new().await;

    harness
        .executor
        .complete(EffectCompletion {
            id: harness.watch_id,
            scope: harness.scope.clone(),
            result: EffectResult::Failed(EffectFailureCode::WatchFailed),
        })
        .await
        .expect("retire watch");
    harness.driver.run_cycle().await.expect("retire cycle");
    let draws_after_retire = harness.draw_count();

    let mut stale_batches = 0_u64;
    let mut stale_completions = 0_u64;
    for sequence in 1..=32_u64 {
        harness
            .ingress
            .send_service(harness.batch(vec![delta("session-1", sequence)]))
            .await
            .expect("retired batch");
        let report = harness.driver.run_cycle().await.expect("stale batch cycle");
        stale_batches = stale_batches.saturating_add(report.stale_service_batches);
        assert_eq!(report.draws, 0);

        harness
            .executor
            .complete(EffectCompletion {
                id: EffectId(50_000 + sequence),
                scope: EffectScope::root(),
                result: EffectResult::ScopeCancelled,
            })
            .await
            .expect("stale completion");
        let completion = harness
            .driver
            .run_cycle()
            .await
            .expect("stale completion cycle");
        stale_completions = stale_completions.saturating_add(completion.stale_completions);
        assert_eq!(completion.draws, 0);
    }

    assert_eq!(harness.draw_count(), draws_after_retire);
    assert!(stale_batches > 0);
    assert!(stale_completions > 0);
    PerfHarness::emit(
        "stale_isolation",
        &[
            ("stale_batches", stale_batches.to_string()),
            ("stale_completions", stale_completions.to_string()),
            ("draw_delta", "0".to_owned()),
        ],
    );
}

#[tokio::test(flavor = "current_thread")]
async fn gap_resync_restores_exact_cursor() {
    let mut harness = PerfHarness::new().await;
    let started = Instant::now();

    harness
        .ingress
        .send_service(harness.batch(vec![delta("session-1", 2)]))
        .await
        .expect("gap batch");
    harness.driver.run_cycle().await.expect("gap cycle");
    assert_eq!(
        harness.driver.state().session.recovery,
        RecoveryState::Resyncing
    );
    let gap_count = 1_u64;

    let resync = harness
        .effects
        .lock()
        .expect("effects lock")
        .iter()
        .find(|effect| matches!(effect.kind, EffectKind::ResyncSession { .. }))
        .cloned()
        .expect("resync effect");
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
        .expect("resync completion");
    harness.driver.run_cycle().await.expect("resync cycle");
    let resync_count = 1_u64;
    assert_eq!(harness.driver.state().conversation.applied_sequence, 10);
    assert!(started.elapsed() <= DEADLINE);

    let replacement_watch_id = latest_watch_id(&harness.effects);
    let mut resumed = harness.batch(vec![delta("session-1", 11)]);
    resumed.effect_id = replacement_watch_id;
    harness.ingress.send_service(resumed).await.expect("resume");
    harness.driver.run_cycle().await.expect("resume cycle");
    assert_eq!(harness.driver.state().conversation.applied_sequence, 11);

    PerfHarness::emit(
        "gap_resync",
        &[
            ("gap_count", gap_count.to_string()),
            ("resync_count", resync_count.to_string()),
            ("final_cursor", "11".to_owned()),
            ("elapsed_us", micros(started.elapsed()).to_string()),
        ],
    );
}
