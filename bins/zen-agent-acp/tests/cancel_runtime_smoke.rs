use zen_agent_acp::cancel::{
    classify_cancel_reply, stable_cancel_request_id, CancelIdentity, CancelRpcDisposition,
};
use zen_agent_client::{CancelTurnOutcomeSnapshot, CancelTurnSnapshot};

fn reply(outcome: CancelTurnOutcomeSnapshot) -> CancelTurnSnapshot {
    CancelTurnSnapshot {
        session_id: "zen-1".into(),
        turn_id: "turn-1".into(),
        outcome,
        terminal_state: None,
        last_event_sequence: 7,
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
