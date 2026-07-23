use zen_agent_acp::map::events::{map_zen_event, MappedZenEvent};
use zen_agent_client::RuntimeEventSnapshot;

fn event(sequence: u64, event_type: &str, payload_json: serde_json::Value) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-1".to_owned(),
        sequence_no: sequence,
        event_type: event_type.to_owned(),
        payload_json: payload_json.to_string(),
        recorded_at: String::new(),
        requested_after_sequence_no: sequence.saturating_sub(1),
        latest_sequence_no: sequence,
        replay_kind: "watch".to_owned(),
        stream_terminal: false,
    }
}

#[test]
fn model_reliability_projection_maps_progress_then_one_safe_terminal_failure() {
    let retry = map_zen_event(
        &event(
            1,
            "ModelRetryScheduled",
            serde_json::json!({
                "next_attempt_no": 2,
                "delay_ms": 1000,
                "raw_error": "Bearer secret"
            }),
        ),
        "turn-1",
    )
    .unwrap();
    assert_eq!(
        retry,
        MappedZenEvent::RecoveryProgress {
            sequence: 1,
            kind: "retry".to_owned(),
            message: "retry attempt 2 in 1000ms".to_owned(),
        }
    );

    let failed = map_zen_event(
        &event(
            2,
            "AssistantTurnFailed",
            serde_json::json!({
                "turn_id": "turn-1",
                "category": "timeout",
                "display_message": "https://provider.internal Bearer secret",
                "recovery_path": "retry_exhausted"
            }),
        ),
        "turn-1",
    )
    .unwrap();
    assert_eq!(
        failed,
        MappedZenEvent::Failed {
            sequence: 2,
            category: "timeout".to_owned(),
            message: "model request timed out".to_owned(),
            recovery_path: "retry_exhausted".to_owned(),
        }
    );
    assert!(!format!("{failed:?}").contains("provider.internal"));
    assert!(!format!("{failed:?}").contains("Bearer secret"));
}

#[test]
fn model_reliability_projection_preserves_bounded_partial_interruption() {
    let partial = "p".repeat(4_100);
    let interrupted = map_zen_event(
        &event(
            3,
            "AssistantTurnInterrupted",
            serde_json::json!({
                "turn_id": "turn-1",
                "category": "stream_interrupted",
                "partial_text": partial,
                "partial_output_preserved": true,
                "recovery_path": "partial_output_preserved"
            }),
        ),
        "turn-1",
    )
    .unwrap();
    assert_eq!(
        interrupted,
        MappedZenEvent::Interrupted {
            sequence: 3,
            category: "stream_interrupted".to_owned(),
            message: "model call interrupted".to_owned(),
            partial_text: format!("{}\n[partial output truncated]", "p".repeat(4_000)),
            partial_output_preserved: true,
            recovery_path: "partial_output_preserved".to_owned(),
        }
    );
}
