use zen_agent_app::{CancelTurnInput, CancelTurnOutcome, CancelTurnResult};

#[test]
fn v0_15_2_m1_cancel_turn_app_contract_is_typed() {
    let input = CancelTurnInput {
        session_id: "session-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        reason: "client requested cancellation".to_owned(),
        request_id: "cancel-1".to_owned(),
    };
    let result = CancelTurnResult {
        session_id: input.session_id.clone(),
        turn_id: input.turn_id.clone(),
        outcome: CancelTurnOutcome::AlreadyTerminal,
        terminal_state: Some("COMPLETED".to_owned()),
        last_event_sequence: 9,
    };
    assert_eq!(result.session_id, "session-1");
    assert_eq!(result.outcome, CancelTurnOutcome::AlreadyTerminal);
}
