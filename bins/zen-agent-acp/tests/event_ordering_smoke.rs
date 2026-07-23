use zen_agent_acp::{
    map::events::{map_zen_event, EventIgnoreReason, MappedZenEvent},
    permission::ApprovalResolution,
    turn::{PreCorrelationBuffer, SequenceDecision, SequenceTracker},
};
use zen_agent_client::RuntimeEventSnapshot;

fn event(sequence: u64, event_type: &str, payload: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-1".into(),
        sequence_no: sequence,
        event_type: event_type.into(),
        payload_json: payload.into(),
        recorded_at: String::new(),
        requested_after_sequence_no: 0,
        latest_sequence_no: sequence,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

#[test]
fn map_matching_delta_completion_and_denied_approval() {
    assert_eq!(
        map_zen_event(
            &event(
                8,
                "AssistantDelta",
                r#"{"turn_id":"turn-1","delta_text":"hello"}"#
            ),
            "turn-1",
        )
        .unwrap(),
        MappedZenEvent::AgentText {
            sequence: 8,
            text: "hello".into()
        }
    );
    assert_eq!(
        map_zen_event(
            &event(9, "AssistantTurnCompleted", r#"{"turn_id":"turn-1"}"#),
            "turn-1",
        )
        .unwrap(),
        MappedZenEvent::Completed { sequence: 9 }
    );
    assert_eq!(
        map_zen_event(
            &event(
                10,
                "ApprovalResolved",
                r#"{"turn_id":"turn-1","approval_request_id":"approval-1","tool_call_id":"tool-1","decision":"DENIED"}"#,
            ),
            "turn-1",
        )
        .unwrap(),
        MappedZenEvent::ApprovalResolved {
            sequence: 10,
            approval_request_id: "approval-1".into(),
            turn_id: "turn-1".into(),
            tool_call_id: "tool-1".into(),
            resolution: ApprovalResolution::Denied,
        }
    );
}

#[test]
fn map_wrong_turn_isolated_but_missing_turn_and_malformed_fail_closed() {
    let wrong = map_zen_event(
        &event(
            8,
            "AssistantDelta",
            r#"{"turn_id":"other","delta_text":"secret"}"#,
        ),
        "turn-1",
    )
    .unwrap();
    assert_eq!(
        wrong,
        MappedZenEvent::Ignored {
            sequence: 8,
            reason: EventIgnoreReason::WrongTurn,
        }
    );

    for bad in [
        event(9, "AssistantDelta", r#"{"delta_text":"secret"}"#),
        event(9, "AssistantTurnCompleted", "not-json-secret"),
    ] {
        let error = map_zen_event(&bad, "turn-1").unwrap_err();
        assert_eq!(error.public_code(), "acp.event.invalid");
        assert!(!error.to_string().contains("secret"));
    }
    let approval = event(9, "ApprovalRequired", r#"{"turn_id":"turn-1"}"#);
    let error = map_zen_event(&approval, "turn-1").unwrap_err();
    assert_eq!(error.public_code(), "acp.tool_projection.invalid_event");
}

#[test]
fn matching_turn_cancelled_is_typed_and_wrong_turn_is_ignored() {
    let payload = r#"{"session_id":"zen-1","task_id":"task-1","turn_id":"turn-1","cancel_request_id":"cancel-1","reason":"client","quiesced_at":"2026-07-20T00:00:00Z","last_tool_call_id":null,"terminal_outcome":"CANCELLED"}"#;
    assert_eq!(
        map_zen_event(&event(12, "TurnCancelled", payload), "turn-1").unwrap(),
        MappedZenEvent::TurnCancelled {
            sequence: 12,
            session_id: "zen-1".into(),
            turn_id: "turn-1".into(),
            cancel_request_id: "cancel-1".into(),
        }
    );

    let wrong = payload.replace("turn-1", "turn-2");
    assert_eq!(
        map_zen_event(&event(13, "TurnCancelled", &wrong), "turn-1").unwrap(),
        MappedZenEvent::Ignored {
            sequence: 13,
            reason: EventIgnoreReason::WrongTurn,
        }
    );
}

#[test]
fn sequence_accepts_contiguous_dedupes_and_rejects_gap() {
    let mut tracker = SequenceTracker::new(7);
    assert_eq!(tracker.observe(8).unwrap(), SequenceDecision::Accept);
    assert_eq!(tracker.observe(8).unwrap(), SequenceDecision::Duplicate);
    assert_eq!(tracker.observe(0).unwrap(), SequenceDecision::LegacyAccept);
    assert_eq!(tracker.observe(9).unwrap(), SequenceDecision::Accept);
    assert!(tracker.observe(11).is_err());
    assert_eq!(tracker.last_sequence(), 9);
}

#[test]
fn recovery_progress_precedes_one_correlated_terminal_failure() {
    let mut tracker = SequenceTracker::new(19);
    let events = [
        event(
            20,
            "ModelRetryScheduled",
            r#"{"turn_id":"turn-1","next_attempt_no":2,"delay_ms":1000}"#,
        ),
        event(
            21,
            "AssistantTurnFailed",
            r#"{"turn_id":"turn-1","category":"timeout","display_message":"Bearer secret","recovery_path":"retry_exhausted"}"#,
        ),
    ];
    let mapped = events
        .iter()
        .map(|item| {
            assert_eq!(
                tracker.observe(item.sequence_no).unwrap(),
                SequenceDecision::Accept
            );
            map_zen_event(item, "turn-1").unwrap()
        })
        .collect::<Vec<_>>();

    assert!(matches!(
        &mapped[0],
        MappedZenEvent::RecoveryProgress { sequence: 20, .. }
    ));
    assert_eq!(
        mapped[1],
        MappedZenEvent::Failed {
            sequence: 21,
            category: "timeout".to_owned(),
            message: "model request timed out".to_owned(),
            recovery_path: "retry_exhausted".to_owned(),
        }
    );
    assert!(!format!("{mapped:?}").contains("Bearer secret"));
}

#[test]
fn prebuffer_is_fifo_and_enforces_both_bounds() {
    let first = event(8, "Other", "a");
    let second = event(9, "Other", "bb");
    let one_size = PreCorrelationBuffer::event_size(&first);
    let two_size = PreCorrelationBuffer::event_size(&second);
    let mut buffer = PreCorrelationBuffer::new(2, one_size + two_size);
    buffer.push(first.clone()).unwrap();
    buffer.push(second.clone()).unwrap();
    assert_eq!(buffer.drain().collect::<Vec<_>>(), vec![first, second]);

    let mut count_limited = PreCorrelationBuffer::new(1, usize::MAX);
    count_limited.push(event(1, "Other", "a")).unwrap();
    assert!(count_limited.push(event(2, "Other", "b")).is_err());

    let item = event(1, "Other", "abc");
    let mut byte_limited =
        PreCorrelationBuffer::new(2, PreCorrelationBuffer::event_size(&item) - 1);
    assert!(byte_limited.push(item).is_err());
}
