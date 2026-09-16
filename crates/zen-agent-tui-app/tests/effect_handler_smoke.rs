use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{mpsc, watch, Semaphore};
use tokio::time::timeout;
use zen_agent_tui_app::app::{SubmitDisposition, WatchMode};
use zen_agent_tui_app::effect::{
    effect_failure_code, reconnect_delay, submit_prompt_disposition, Effect, EffectCompletion,
    EffectExecutor, EffectFailureCode, EffectHandler, EffectId, EffectKind, EffectResult,
    EffectRuntime, EffectScope,
};
use zen_agent_tui_app::runtime::{RuntimeIngress, ScopedServiceBatch};

#[derive(Clone)]
struct FakeHandler {
    calls: mpsc::Sender<Effect>,
    gates: Arc<Mutex<HashMap<EffectId, Arc<Semaphore>>>>,
    results: Arc<Mutex<HashMap<EffectId, EffectResult>>>,
}

impl FakeHandler {
    fn new() -> (Self, mpsc::Receiver<Effect>) {
        let (calls, receiver) = mpsc::channel(128);
        (
            Self {
                calls,
                gates: Arc::new(Mutex::new(HashMap::new())),
                results: Arc::new(Mutex::new(HashMap::new())),
            },
            receiver,
        )
    }

    fn block(&self, id: EffectId) -> Arc<Semaphore> {
        let gate = Arc::new(Semaphore::new(0));
        self.gates.lock().unwrap().insert(id, gate.clone());
        gate
    }

    fn result(&self, id: EffectId, result: EffectResult) {
        self.results.lock().unwrap().insert(id, result);
    }
}

#[async_trait::async_trait]
impl EffectHandler for FakeHandler {
    async fn run(
        &self,
        effect: Effect,
        _service_tx: mpsc::Sender<ScopedServiceBatch>,
        watch_ready: Option<watch::Sender<bool>>,
    ) -> Option<EffectCompletion> {
        self.calls.send(effect.clone()).await.unwrap();
        let gate = self.gates.lock().unwrap().get(&effect.id).cloned();
        if let Some(gate) = gate {
            gate.acquire().await.unwrap().forget();
        }

        if matches!(effect.kind, EffectKind::WatchEvents { .. }) {
            if let Some(result) = self.results.lock().unwrap().remove(&effect.id) {
                return Some(EffectCompletion {
                    id: EffectId(999_999),
                    scope: EffectScope::root(),
                    result,
                });
            }
            watch_ready
                .expect("watch effects receive their readiness sender")
                .send_replace(true);
            return None;
        }

        let result = self
            .results
            .lock()
            .unwrap()
            .remove(&effect.id)
            .unwrap_or(EffectResult::ScopeCancelled);
        Some(EffectCompletion {
            id: EffectId(999_999),
            scope: EffectScope::root(),
            result,
        })
    }
}

fn scope(generation: u64, session_id: &str) -> EffectScope {
    EffectScope {
        generation,
        session_id: Some(session_id.to_owned()),
    }
}

fn effect(id: u64, scope: EffectScope, kind: EffectKind) -> Effect {
    Effect::new(EffectId(id), scope, kind)
}

fn runtime(handler: FakeHandler) -> (EffectRuntime<FakeHandler>, mpsc::Receiver<EffectCompletion>) {
    let (executor, completion_rx) = EffectExecutor::new();
    let (ingress, queues) = RuntimeIngress::new(completion_rx);
    let service_tx = ingress.service_sender();
    let completion_rx = queues.completion_rx;
    (
        EffectRuntime::new(handler, executor, service_tx),
        completion_rx,
    )
}

#[tokio::test]
async fn dispatch_returns_while_unary_handler_is_pending_and_preserves_identity() {
    let (handler, mut calls) = FakeHandler::new();
    let original_scope = scope(1, "session-1");
    let gate = handler.block(EffectId(7));
    handler.result(EffectId(7), EffectResult::Connected);
    let (mut runtime, mut completions) = runtime(handler);

    runtime.dispatch(effect(7, original_scope.clone(), EffectKind::Connect));

    assert_eq!(calls.recv().await.unwrap().id, EffectId(7));
    assert!(timeout(Duration::from_millis(10), completions.recv())
        .await
        .is_err());
    gate.add_permits(1);
    let completion = timeout(Duration::from_secs(1), completions.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(completion.id, EffectId(7));
    assert_eq!(completion.scope, original_scope);
    assert_eq!(completion.result, EffectResult::Connected);
}

#[tokio::test]
async fn cancel_scope_aborts_only_matching_tasks() {
    let (handler, mut calls) = FakeHandler::new();
    let old_scope = scope(1, "session-old");
    let current_scope = scope(2, "session-current");
    let old_gate = handler.block(EffectId(1));
    let current_gate = handler.block(EffectId(2));
    let (mut runtime, mut completions) = runtime(handler);

    runtime.dispatch(effect(1, old_scope.clone(), EffectKind::Connect));
    runtime.dispatch(effect(2, current_scope.clone(), EffectKind::Connect));
    calls.recv().await.unwrap();
    calls.recv().await.unwrap();
    runtime.dispatch(effect(
        3,
        current_scope.clone(),
        EffectKind::CancelScope {
            cancelled_scope: old_scope,
        },
    ));
    old_gate.add_permits(1);
    current_gate.add_permits(1);

    let first = timeout(Duration::from_secs(1), completions.recv())
        .await
        .unwrap()
        .unwrap();
    let second = timeout(Duration::from_secs(1), completions.recv())
        .await
        .unwrap()
        .unwrap();
    let mut ids = vec![first.id, second.id];
    ids.sort();
    assert_eq!(ids, vec![EffectId(2), EffectId(3)]);
    assert!(timeout(Duration::from_millis(20), completions.recv())
        .await
        .is_err());
}

#[tokio::test]
async fn completion_already_queued_before_cancellation_keeps_old_scope() {
    let (handler, mut calls) = FakeHandler::new();
    let old_scope = scope(1, "session-old");
    let current_scope = scope(2, "session-current");
    let (mut runtime, mut completions) = runtime(handler);

    runtime.dispatch(effect(1, old_scope.clone(), EffectKind::Connect));
    calls.recv().await.unwrap();
    timeout(Duration::from_secs(1), async {
        while completions.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    runtime.dispatch(effect(
        2,
        current_scope,
        EffectKind::CancelScope {
            cancelled_scope: old_scope.clone(),
        },
    ));

    let completion = completions.recv().await.unwrap();
    assert_eq!(completion.id, EffectId(1));
    assert_eq!(completion.scope, old_scope);
}

#[tokio::test]
async fn submit_waits_for_same_scope_watch_ready_value() {
    let (handler, mut calls) = FakeHandler::new();
    let selected_scope = scope(3, "session-3");
    let watch_gate = handler.block(EffectId(10));
    let (mut runtime, _completions) = runtime(handler);

    runtime.dispatch(effect(
        10,
        selected_scope.clone(),
        EffectKind::WatchEvents {
            session_id: "session-3".to_owned(),
            after_sequence: 0,
        },
    ));
    assert_eq!(calls.recv().await.unwrap().id, EffectId(10));
    runtime.dispatch(effect(
        11,
        selected_scope,
        EffectKind::SubmitPrompt {
            session_id: "session-3".to_owned(),
            text: "hello".to_owned(),
            skills: Vec::new(),
        },
    ));

    assert!(timeout(Duration::from_millis(20), calls.recv())
        .await
        .is_err());
    watch_gate.add_permits(1);
    let submit = timeout(Duration::from_secs(1), calls.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(submit.id, EffectId(11));
}

#[tokio::test]
async fn replacement_watch_aborts_the_previous_same_scope_task() {
    let (handler, mut calls) = FakeHandler::new();
    let selected_scope = scope(3, "session-3");
    let old_gate = handler.block(EffectId(10));
    let replacement_gate = handler.block(EffectId(11));
    let (mut runtime, _completions) = runtime(handler);

    runtime.dispatch(effect(
        10,
        selected_scope.clone(),
        EffectKind::WatchEvents {
            session_id: "session-3".to_owned(),
            after_sequence: 0,
        },
    ));
    assert_eq!(calls.recv().await.unwrap().id, EffectId(10));
    runtime.dispatch(effect(
        11,
        selected_scope,
        EffectKind::WatchEvents {
            session_id: "session-3".to_owned(),
            after_sequence: 4,
        },
    ));
    assert_eq!(calls.recv().await.unwrap().id, EffectId(11));

    assert_eq!(runtime.running_task_count(), 1);
    old_gate.add_permits(1);
    replacement_gate.add_permits(1);
}

#[tokio::test]
async fn submit_waiting_on_scope_survives_watch_replacement_until_new_ready() {
    let (handler, mut calls) = FakeHandler::new();
    let selected_scope = scope(5, "session-5");
    let old_gate = handler.block(EffectId(30));
    let replacement_gate = handler.block(EffectId(32));
    let (mut runtime, _completions) = runtime(handler);

    runtime.dispatch(effect(
        30,
        selected_scope.clone(),
        EffectKind::WatchEvents {
            session_id: "session-5".to_owned(),
            after_sequence: 0,
        },
    ));
    assert_eq!(calls.recv().await.unwrap().id, EffectId(30));
    runtime.dispatch(effect(
        31,
        selected_scope.clone(),
        EffectKind::SubmitPrompt {
            session_id: "session-5".to_owned(),
            text: "hello".to_owned(),
            skills: Vec::new(),
        },
    ));
    runtime.dispatch(effect(
        32,
        selected_scope,
        EffectKind::WatchEvents {
            session_id: "session-5".to_owned(),
            after_sequence: 4,
        },
    ));
    assert_eq!(calls.recv().await.unwrap().id, EffectId(32));
    assert!(timeout(Duration::from_millis(20), calls.recv())
        .await
        .is_err());

    replacement_gate.add_permits(1);
    let submit = timeout(Duration::from_secs(1), calls.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(submit.id, EffectId(31));
    old_gate.add_permits(1);
}

#[tokio::test]
async fn dropping_runtime_aborts_pending_handler_tasks() {
    let (handler, mut calls) = FakeHandler::new();
    let gate = handler.block(EffectId(40));
    let observer = handler.clone();
    let (mut runtime, _completions) = runtime(handler);
    runtime.dispatch(effect(40, scope(6, "session-6"), EffectKind::Connect));
    calls.recv().await.unwrap();
    assert_eq!(Arc::strong_count(&gate), 3);

    drop(runtime);
    tokio::task::yield_now().await;

    assert_eq!(Arc::strong_count(&gate), 2);
    drop(observer);
}

#[tokio::test]
async fn watch_failure_before_ready_keeps_submit_waiting_for_replacement_watch() {
    let (handler, mut calls) = FakeHandler::new();
    let selected_scope = scope(4, "session-4");
    handler.result(
        EffectId(20),
        EffectResult::WatchFailed {
            session_id: "session-4".to_owned(),
        },
    );
    let (mut runtime, mut completions) = runtime(handler);

    runtime.dispatch(effect(
        20,
        selected_scope.clone(),
        EffectKind::WatchEvents {
            session_id: "session-4".to_owned(),
            after_sequence: 0,
        },
    ));
    assert_eq!(calls.recv().await.unwrap().id, EffectId(20));
    timeout(Duration::from_secs(1), async {
        while completions.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    runtime.dispatch(effect(
        21,
        selected_scope,
        EffectKind::SubmitPrompt {
            session_id: "session-4".to_owned(),
            text: "hello".to_owned(),
            skills: Vec::new(),
        },
    ));

    let first = completions.recv().await.unwrap();
    assert_eq!(first.id, EffectId(20));
    assert!(timeout(Duration::from_millis(20), calls.recv())
        .await
        .is_err());
    assert!(timeout(Duration::from_millis(20), completions.recv())
        .await
        .is_err());

    runtime.dispatch(effect(
        22,
        scope(4, "session-4"),
        EffectKind::WatchEvents {
            session_id: "session-4".to_owned(),
            after_sequence: 0,
        },
    ));
    assert_eq!(calls.recv().await.unwrap().id, EffectId(22));
    assert_eq!(
        timeout(Duration::from_secs(1), calls.recv())
            .await
            .unwrap()
            .unwrap()
            .id,
        EffectId(21)
    );
}

#[test]
fn failure_codes_are_exact_for_every_typed_operation() {
    let scope = scope(1, "session-1");
    let cases = [
        (EffectKind::Connect, EffectFailureCode::ConnectFailed),
        (
            EffectKind::CreateSession,
            EffectFailureCode::CreateSessionFailed,
        ),
        (
            EffectKind::ListSessions,
            EffectFailureCode::ListSessionsFailed,
        ),
        (
            EffectKind::LoadSession {
                session_id: "session-1".to_owned(),
            },
            EffectFailureCode::LoadSessionFailed,
        ),
        (
            EffectKind::WatchEvents {
                session_id: "session-1".to_owned(),
                after_sequence: 0,
            },
            EffectFailureCode::WatchFailed,
        ),
        (
            EffectKind::SubmitPrompt {
                session_id: "session-1".to_owned(),
                text: "hello".to_owned(),
                skills: Vec::new(),
            },
            EffectFailureCode::SubmitFailed,
        ),
        (
            EffectKind::InterruptSession {
                session_id: "session-1".to_owned(),
            },
            EffectFailureCode::InterruptFailed,
        ),
        (
            EffectKind::ResyncSession {
                session_id: "session-1".to_owned(),
            },
            EffectFailureCode::ResyncFailed,
        ),
        (
            EffectKind::Reconnect {
                session_id: "session-1".to_owned(),
                after_sequence: 4,
                attempt: 2,
            },
            EffectFailureCode::ReconnectFailed,
        ),
        (
            EffectKind::RespondApproval {
                session_id: "session-1".to_owned(),
                approval_request_id: "approval-1".to_owned(),
                decision: zen_agent_tui_app::app::ApprovalDecision::Approve,
                approval_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
            },
            EffectFailureCode::ApprovalFailed,
        ),
    ];

    for (index, (kind, expected)) in cases.into_iter().enumerate() {
        let effect = effect(index as u64 + 1, scope.clone(), kind);
        assert_eq!(effect_failure_code(&effect.kind), expected);
    }
}

#[test]
fn reconnect_delay_is_deterministic_exponential_nonzero_and_capped() {
    let delays: Vec<_> = (0..=16).map(reconnect_delay).collect();

    assert_eq!(delays, (0..=16).map(reconnect_delay).collect::<Vec<_>>());
    assert!(delays.iter().all(|delay| !delay.is_zero()));
    assert!(delays.iter().all(|delay| *delay <= Duration::from_secs(5)));
    assert!(delays.windows(2).take(6).all(|pair| pair[1] > pair[0]));
    assert_eq!(reconnect_delay(u32::MAX), Duration::from_secs(5));
    assert_ne!(reconnect_delay(1), Duration::from_millis(200));
}

#[test]
fn service_batch_contract_remains_safe_and_typed() {
    let batch = ScopedServiceBatch {
        effect_id: EffectId(1),
        scope: scope(1, "session-1"),
        session_id: "session-1".to_owned(),
        effective_mode: WatchMode::Stream,
        notice_code: None,
        events: Vec::new(),
    };
    assert!(batch.events.is_empty());
}

#[test]
fn service_idle_submit_is_a_completed_disposition() {
    assert_eq!(
        submit_prompt_disposition("IDLE", "COMPLETED", ""),
        Some(SubmitDisposition::Completed)
    );
    assert_eq!(
        submit_prompt_disposition("idle", "completed", ""),
        Some(SubmitDisposition::Completed)
    );
}

#[test]
fn task_waiting_approval_is_a_waiting_disposition() {
    assert_eq!(
        submit_prompt_disposition("IDLE", "WAITING_APPROVAL", "approval-1"),
        Some(SubmitDisposition::WaitingApproval)
    );
}
