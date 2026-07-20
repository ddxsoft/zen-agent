use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use zen_agent_acp::cancel::{
    classify_cancel_reply, handle_cancel_notification, stable_cancel_request_id, CancelIdentity,
    CancelRpcDisposition, CancelTurnInput,
};
use zen_agent_acp::error::BridgeError;
use zen_agent_acp::session_runtime::{
    AcpSessionRegistry, AcpSessionState, CancelStartOutcome, SessionHealth, TerminalClaim,
    TerminalClaimOutcome,
};
use zen_agent_acp::turn::{InFlightTurn, TurnState};
use zen_agent_acp::zen_client::{ApprovalDecisionInput, ZenEventWatcher, ZenTurnPort};
use zen_agent_client::{
    ApprovalResponseSnapshot, CancelTurnOutcomeSnapshot, CancelTurnSnapshot, SubmitPromptSnapshot,
};

fn reply(outcome: CancelTurnOutcomeSnapshot) -> CancelTurnSnapshot {
    CancelTurnSnapshot {
        session_id: "zen-1".into(),
        turn_id: "turn-1".into(),
        outcome,
        terminal_state: None,
        last_event_sequence: 7,
    }
}

async fn ready_registry() -> AcpSessionRegistry {
    let registry = AcpSessionRegistry::new(1);
    registry
        .insert(AcpSessionState {
            acp_session_id: "acp-1".into(),
            zen_session_id: "zen-1".into(),
            authorization_root: PathBuf::from("E:/workspace"),
            working_directory: PathBuf::from("E:/workspace"),
            cursor: 7,
            health: SessionHealth::Ready,
            in_flight: None,
        })
        .await
        .unwrap();
    registry
}

async fn begin_streaming_turn(registry: &AcpSessionRegistry, turn_id: &str) {
    registry
        .begin_turn(
            "acp-1",
            InFlightTurn::new(
                "request-1".into(),
                turn_id.into(),
                7,
                Duration::from_secs(60),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        registry.mark_submit_confirmed("acp-1").await.unwrap(),
        TurnState::Streaming
    );
}

#[derive(Clone)]
struct RecordingCancelPort {
    outcome: CancelTurnOutcomeSnapshot,
    calls: Arc<Mutex<Vec<CancelTurnInput>>>,
    never_returns: bool,
}

impl RecordingCancelPort {
    fn new(outcome: CancelTurnOutcomeSnapshot) -> Self {
        Self {
            outcome,
            calls: Arc::new(Mutex::new(Vec::new())),
            never_returns: false,
        }
    }

    fn never_returns() -> Self {
        Self {
            outcome: CancelTurnOutcomeSnapshot::Accepted,
            calls: Arc::new(Mutex::new(Vec::new())),
            never_returns: true,
        }
    }

    fn calls(&self) -> Vec<CancelTurnInput> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl ZenTurnPort for RecordingCancelPort {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        unreachable!()
    }

    async fn submit_prompt_with_turn(
        &self,
        _: &str,
        _: &str,
        _: String,
    ) -> Result<SubmitPromptSnapshot, BridgeError> {
        unreachable!()
    }

    async fn respond_approval(
        &self,
        _: ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError> {
        unreachable!()
    }

    async fn cancel_turn(&self, input: CancelTurnInput) -> Result<CancelTurnSnapshot, BridgeError> {
        self.calls.lock().unwrap().push(input.clone());
        if self.never_returns {
            std::future::pending::<()>().await;
        }
        Ok(CancelTurnSnapshot {
            session_id: input.identity.zen_session_id,
            turn_id: input.identity.turn_id,
            outcome: self.outcome.clone(),
            terminal_state: None,
            last_event_sequence: 7,
        })
    }
}

#[test]
fn cancel_request_id_is_stable_bounded_and_turn_scoped() {
    let first = stable_cancel_request_id("acp-1", "turn-1");
    assert_eq!(first, stable_cancel_request_id("acp-1", "turn-1"));
    assert_ne!(first, stable_cancel_request_id("acp-1", "turn-2"));
    assert!(first.chars().count() <= 128);
}

#[test]
fn accepted_and_already_cancelling_wait_for_terminal_event() {
    let identity = CancelIdentity::new("acp-1", "zen-1", "turn-1");
    assert_eq!(
        classify_cancel_reply(&identity, reply(CancelTurnOutcomeSnapshot::Accepted)).unwrap(),
        CancelRpcDisposition::AwaitTerminal
    );
    assert_eq!(
        classify_cancel_reply(
            &identity,
            reply(CancelTurnOutcomeSnapshot::AlreadyCancelling)
        )
        .unwrap(),
        CancelRpcDisposition::AwaitTerminal
    );
    assert_eq!(
        classify_cancel_reply(&identity, reply(CancelTurnOutcomeSnapshot::AlreadyTerminal))
            .unwrap(),
        CancelRpcDisposition::ObserveExistingTerminal
    );
    assert_eq!(
        classify_cancel_reply(&identity, reply(CancelTurnOutcomeSnapshot::NotFound))
            .unwrap_err()
            .public_code(),
        "acp.cancel.not_found"
    );
}

#[test]
fn mismatched_cancel_reply_fails_closed() {
    let identity = CancelIdentity::new("acp-1", "zen-1", "turn-1");
    let mut mismatched = reply(CancelTurnOutcomeSnapshot::Accepted);
    mismatched.turn_id = "turn-2".into();

    assert_eq!(
        classify_cancel_reply(&identity, mismatched)
            .unwrap_err()
            .public_code(),
        "acp.cancel.identity_mismatch"
    );
}

#[tokio::test]
async fn registry_owns_one_cancel_identity_and_one_terminal_winner() {
    let registry = ready_registry().await;
    begin_streaming_turn(&registry, "turn-1").await;

    let first = registry.begin_cancel("acp-1").await.unwrap();
    let identity = match first {
        CancelStartOutcome::Dispatch(identity) => identity,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        registry.begin_cancel("acp-1").await.unwrap(),
        CancelStartOutcome::Duplicate(identity.clone())
    );
    registry
        .mark_cancel_rpc_disposition("acp-1", &identity, CancelRpcDisposition::AwaitTerminal)
        .await
        .unwrap();
    assert_eq!(
        registry
            .claim_terminal(
                "acp-1",
                TerminalClaim::Cancelled {
                    cancel_request_id: identity.cancel_request_id.clone(),
                },
            )
            .await
            .unwrap(),
        TerminalClaimOutcome::Won
    );
    assert_eq!(
        registry
            .claim_terminal("acp-1", TerminalClaim::Completed)
            .await
            .unwrap(),
        TerminalClaimOutcome::Lost(TurnState::Cancelled)
    );
    registry
        .finalize_terminal_delivery("acp-1", TurnState::Cancelled)
        .await
        .unwrap();

    let session = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(session.health, SessionHealth::Ready);
    assert!(session.in_flight.is_none());
}

#[tokio::test]
async fn cancel_without_active_turn_is_a_safe_noop() {
    let registry = ready_registry().await;
    assert_eq!(
        registry.begin_cancel("acp-1").await.unwrap(),
        CancelStartOutcome::NoActiveTurn
    );
    assert_eq!(
        registry.get_by_acp("acp-1").await.unwrap().health,
        SessionHealth::Ready
    );
}

#[tokio::test]
async fn late_cancel_rpc_result_cannot_overwrite_an_existing_terminal_winner() {
    let registry = ready_registry().await;
    begin_streaming_turn(&registry, "turn-1").await;
    let identity = match registry.begin_cancel("acp-1").await.unwrap() {
        CancelStartOutcome::Dispatch(identity) => identity,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        registry
            .claim_terminal("acp-1", TerminalClaim::Completed)
            .await
            .unwrap(),
        TerminalClaimOutcome::Won
    );

    registry
        .mark_cancel_rpc_disposition("acp-1", &identity, CancelRpcDisposition::AwaitTerminal)
        .await
        .unwrap();
    registry
        .fail_cancel("acp-1", "acp.cancel.rpc_failed")
        .await
        .unwrap();
    let session = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(session.health, SessionHealth::Busy);
    assert_eq!(session.in_flight.unwrap().state, TurnState::Completed);
}

#[tokio::test]
async fn notification_dispatches_one_correlated_cancel_and_duplicate_is_idempotent() {
    let registry = ready_registry().await;
    begin_streaming_turn(&registry, "turn-1").await;
    let turns = RecordingCancelPort::new(CancelTurnOutcomeSnapshot::Accepted);

    handle_cancel_notification("acp-1", &registry, &turns, Duration::from_secs(1))
        .await
        .unwrap();
    handle_cancel_notification("acp-1", &registry, &turns, Duration::from_secs(1))
        .await
        .unwrap();

    let calls = turns.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].identity.zen_session_id, "zen-1");
    assert_eq!(calls[0].identity.turn_id, "turn-1");
    assert_eq!(
        registry
            .get_by_acp("acp-1")
            .await
            .unwrap()
            .in_flight
            .unwrap()
            .state,
        TurnState::Cancelling
    );
}

#[tokio::test]
async fn already_terminal_observes_runtime_winner_without_claiming_cancelled() {
    let registry = ready_registry().await;
    begin_streaming_turn(&registry, "turn-1").await;
    let turns = RecordingCancelPort::new(CancelTurnOutcomeSnapshot::AlreadyTerminal);

    handle_cancel_notification("acp-1", &registry, &turns, Duration::from_secs(1))
        .await
        .unwrap();

    assert_ne!(
        registry
            .get_by_acp("acp-1")
            .await
            .unwrap()
            .in_flight
            .unwrap()
            .state,
        TurnState::Cancelled
    );
}

#[tokio::test]
async fn cancellation_diagnostics_are_bounded_and_do_not_capture_prompt_data() {
    let registry = ready_registry().await;
    for _ in 0..3 {
        assert_eq!(
            registry.begin_cancel("acp-1").await.unwrap(),
            CancelStartOutcome::NoActiveTurn
        );
    }
    begin_streaming_turn(&registry, "turn-1").await;
    let identity = match registry.begin_cancel("acp-1").await.unwrap() {
        CancelStartOutcome::Dispatch(identity) => identity,
        other => panic!("{other:?}"),
    };
    for _ in 0..3 {
        assert_eq!(
            registry.begin_cancel("acp-1").await.unwrap(),
            CancelStartOutcome::Duplicate(identity.clone())
        );
    }
    registry.record_cancel_stale_event().await;
    registry.record_cancel_writer_failure().await;
    let diagnostics = registry.cancel_diagnostics().await;
    assert_eq!(diagnostics.no_active_count, 3);
    assert_eq!(diagnostics.duplicate_count, 3);
    assert_eq!(diagnostics.stale_event_count, 1);
    assert_eq!(diagnostics.writer_failure_count, 1);
    assert!(!format!("{diagnostics:?}").contains("secret-prompt"));
}

#[tokio::test]
async fn cancel_not_found_quarantines_without_fabricating_cancelled() {
    let registry = ready_registry().await;
    begin_streaming_turn(&registry, "turn-1").await;
    let turns = RecordingCancelPort::new(CancelTurnOutcomeSnapshot::NotFound);

    let error = handle_cancel_notification("acp-1", &registry, &turns, Duration::from_secs(1))
        .await
        .unwrap_err();
    assert_eq!(error.public_code(), "acp.cancel.not_found");
    let session = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(
        session.health,
        SessionHealth::Quarantined {
            reason_code: "acp.cancel.not_found"
        }
    );
    assert_ne!(session.in_flight.unwrap().state, TurnState::Cancelled);
}

#[tokio::test]
async fn cancel_rpc_timeout_quarantines_without_cancelled_state() {
    let registry = ready_registry().await;
    begin_streaming_turn(&registry, "turn-1").await;
    let turns = RecordingCancelPort::never_returns();

    let error = handle_cancel_notification("acp-1", &registry, &turns, Duration::ZERO)
        .await
        .unwrap_err();
    assert_eq!(error.public_code(), "acp.cancel.rpc_timeout");
    let session = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(
        session.health,
        SessionHealth::Quarantined {
            reason_code: "acp.cancel.rpc_timeout"
        }
    );
    assert_ne!(session.in_flight.unwrap().state, TurnState::Cancelled);
    assert_eq!(turns.calls().len(), 1);
}
