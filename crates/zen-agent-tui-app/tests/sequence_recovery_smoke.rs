use zen_agent_client::snapshots::{
    RuntimeEventSnapshot, SessionTranscriptSnapshot, TranscriptItemSnapshot,
};
use zen_agent_presentation::{ChatEventInput, ChatEventPayload, UNKNOWN_PAYLOAD_OMITTED_MARKER};
use zen_agent_tui_app::app::{ConversationBlock, WatchMode};
use zen_agent_tui_app::effect::{EffectId, EffectScope};
use zen_agent_tui_app::render::StreamPosture;
use zen_agent_tui_app::runtime::{
    classify_safe_runtime_event, ScopedServiceBatch, SequenceOutcome, SequenceProcessor,
};

fn scope() -> EffectScope {
    EffectScope {
        generation: 1,
        session_id: Some("session-1".to_owned()),
    }
}

fn event(sequence_no: u64, payload: ChatEventPayload) -> ChatEventInput {
    ChatEventInput {
        session_id: "session-1".to_owned(),
        sequence_no,
        event_type: payload.event_type().to_owned(),
        recorded_at: format!("2026-08-08T00:00:{sequence_no:02}Z"),
        payload,
    }
}

fn delta(sequence_no: u64, stream_id: &str, text: &str) -> ChatEventInput {
    event(
        sequence_no,
        ChatEventPayload::AssistantDelta {
            stream_id: stream_id.to_owned(),
            accumulated_text: text.to_owned(),
        },
    )
}

fn batch(events: Vec<ChatEventInput>) -> ScopedServiceBatch {
    ScopedServiceBatch {
        effect_id: EffectId(7),
        scope: scope(),
        session_id: "session-1".to_owned(),
        effective_mode: WatchMode::Stream,
        notice_code: None,
        events,
    }
}

fn batch_with_sequences(sequences: &[u64]) -> ScopedServiceBatch {
    batch(
        sequences
            .iter()
            .map(|sequence| delta(*sequence, "turn-1", &format!("text-{sequence}")))
            .collect(),
    )
}

fn applied(outcome: SequenceOutcome) -> zen_agent_tui_app::app::ProjectedServiceBatch {
    match outcome {
        SequenceOutcome::Applied(batch) => batch,
        other => panic!("expected applied outcome, got {other:?}"),
    }
}

#[test]
fn duplicate_contiguous_and_gap_have_exact_cursor_semantics() {
    let mut processor = SequenceProcessor::new(scope(), 4);

    assert_eq!(
        processor.push(batch_with_sequences(&[4])),
        SequenceOutcome::Duplicate
    );
    assert!(matches!(
        processor.push(batch_with_sequences(&[5])),
        SequenceOutcome::Applied(_)
    ));
    assert!(matches!(
        processor.push(batch_with_sequences(&[6, 8])),
        SequenceOutcome::Gap {
            expected: 7,
            observed: 8,
            ..
        }
    ));
    assert_eq!(processor.applied_sequence(), 5);
    assert!(processor.is_paused());
}

#[test]
fn gap_inside_delta_range_applies_none_of_that_range() {
    let mut processor = SequenceProcessor::new(scope(), 4);

    let outcome = processor.push(batch_with_sequences(&[5, 7]));

    assert!(matches!(
        outcome,
        SequenceOutcome::Gap {
            expected: 6,
            observed: 7,
            ..
        }
    ));
    assert_eq!(processor.applied_sequence(), 4);
    assert!(processor.is_paused());
}

#[test]
fn consecutive_same_stream_deltas_become_one_final_frame_block() {
    let mut processor = SequenceProcessor::new(scope(), 0);

    let projected = applied(processor.push(batch(vec![
        delta(1, "turn-1", "h"),
        delta(2, "turn-1", "he"),
        delta(3, "turn-1", "hello"),
    ])));

    assert_eq!(projected.through_sequence, 3);
    assert_eq!(projected.conversation.len(), 1);
    assert!(matches!(
        &projected.conversation[0],
        ConversationBlock::Assistant(block) if block.text == "hello"
    ));
}

#[test]
fn different_streams_and_control_events_are_never_coalesced() {
    let mut processor = SequenceProcessor::new(scope(), 0);

    let projected = applied(processor.push(batch(vec![
        delta(1, "turn-1", "first"),
        delta(2, "turn-2", "second"),
        event(3, ChatEventPayload::TurnCompleted),
    ])));

    assert_eq!(projected.conversation.len(), 3);
    assert!(matches!(
        projected.conversation[0],
        ConversationBlock::Assistant(_)
    ));
    assert!(matches!(
        projected.conversation[1],
        ConversationBlock::Assistant(_)
    ));
    assert!(matches!(
        projected.conversation[2],
        ConversationBlock::Notice(_)
    ));
}

#[test]
fn unknown_and_malformed_events_project_only_safe_unknown_blocks() {
    let mut processor = SequenceProcessor::new(scope(), 0);

    let projected = applied(processor.push(batch(vec![
        event(
            1,
            ChatEventPayload::Unknown {
                event_type: "FutureEvent".to_owned(),
            },
        ),
        event(
            2,
            ChatEventPayload::Malformed {
                event_type: "AssistantDelta".to_owned(),
            },
        ),
    ])));

    assert_eq!(projected.conversation.len(), 2);
    for block in projected.conversation {
        match block {
            ConversationBlock::Unknown(block) => {
                assert_eq!(block.omission_marker, UNKNOWN_PAYLOAD_OMITTED_MARKER)
            }
            other => panic!("expected safe unknown block, got {other:?}"),
        }
    }
}

#[test]
fn reset_from_transcript_replaces_projection_cursor_and_pause_posture() {
    let mut processor = SequenceProcessor::new(scope(), 0);
    assert!(matches!(
        processor.push(batch_with_sequences(&[2])),
        SequenceOutcome::Gap { .. }
    ));
    let snapshot = SessionTranscriptSnapshot {
        session_id: "session-1".to_owned(),
        items: vec![
            TranscriptItemSnapshot {
                sequence_no: 1,
                role: "user".to_owned(),
                text: "question".to_owned(),
                source_event_type: "UserPromptSubmitted".to_owned(),
                recorded_at: "earlier".to_owned(),
            },
            TranscriptItemSnapshot {
                sequence_no: 2,
                role: "assistant".to_owned(),
                text: "answer".to_owned(),
                source_event_type: "AssistantTurnCompleted".to_owned(),
                recorded_at: "later".to_owned(),
            },
        ],
        runtime_event_count: 10,
        last_event_type: "AssistantTurnCompleted".to_owned(),
    };

    let replacement = processor.reset_from_transcript(scope(), &snapshot);

    assert_eq!(replacement.conversation.len(), 2);
    assert_eq!(replacement.through_sequence, 10);
    assert_eq!(processor.applied_sequence(), 10);
    assert!(!processor.is_paused());
    assert!(matches!(
        processor.push(batch(vec![delta(11, "turn-2", "continued")])),
        SequenceOutcome::Applied(_)
    ));
}

#[test]
fn old_scope_and_wrong_session_batches_are_stale_without_cursor_mutation() {
    let mut processor = SequenceProcessor::new(scope(), 4);
    let mut old_scope = batch_with_sequences(&[5]);
    old_scope.scope.generation = 0;
    let mut wrong_session = batch_with_sequences(&[5]);
    wrong_session.session_id = "session-2".to_owned();

    assert_eq!(processor.push(old_scope), SequenceOutcome::Stale);
    assert_eq!(processor.push(wrong_session), SequenceOutcome::Stale);
    assert_eq!(processor.applied_sequence(), 4);
    assert!(!processor.is_paused());
}

#[test]
fn typed_client_boundary_exposes_one_safe_snapshot_classifier() {
    let classifier: fn(&RuntimeEventSnapshot) -> ChatEventInput = classify_safe_runtime_event;
    let _ = classifier;
}

#[test]
fn completed_and_interrupted_events_emit_typed_posture_for_the_active_stream() {
    for (payload, expected) in [
        (ChatEventPayload::TurnCompleted, StreamPosture::Completed),
        (
            ChatEventPayload::TurnInterrupted,
            StreamPosture::Interrupted,
        ),
    ] {
        let mut processor = SequenceProcessor::new(scope(), 0);
        let projected = applied(processor.push(batch(vec![
            delta(1, "turn-1", "partial"),
            event(2, payload),
        ])));
        let assistant_id = projected
            .conversation
            .iter()
            .find_map(|block| match block {
                ConversationBlock::Assistant(block) => Some(block.meta.id.clone()),
                _ => None,
            })
            .expect("assistant projection");
        assert_eq!(projected.stream_postures.len(), 1);
        assert_eq!(projected.stream_postures[0].block_id, assistant_id);
        assert_eq!(projected.stream_postures[0].posture, expected);
    }
}
