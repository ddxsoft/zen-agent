use time::OffsetDateTime;
use zen_agent_core::{compress_transcript_for_context, ContextCompressionPolicy};
use zen_agent_domain::{CompressionTriggerReason, TranscriptItem, TranscriptItemRole};

#[test]
fn deterministic_compressor_keeps_tail_items_and_emits_projection_text() {
    let items = vec![
        transcript_item(1, TranscriptItemRole::User, "turn-1"),
        transcript_item(2, TranscriptItemRole::Assistant, "reply-1"),
        transcript_item(3, TranscriptItemRole::User, "turn-2"),
        transcript_item(4, TranscriptItemRole::Assistant, "reply-2"),
        transcript_item(5, TranscriptItemRole::User, "turn-3"),
        transcript_item(6, TranscriptItemRole::Assistant, "reply-3"),
    ];

    let decision = compress_transcript_for_context(&items, &ContextCompressionPolicy::for_p4_m2());

    assert!(decision.compressed_block.is_some());
    assert_eq!(decision.through_sequence_no, Some(2));
    assert_eq!(decision.tail_items.len(), 4);
    assert_eq!(decision.tail_items[0].sequence_no, 3);
    assert_eq!(decision.source_first_sequence_no, Some(1));
    assert_eq!(decision.source_event_count, 2);
    assert_eq!(
        decision.compression_reason.as_deref(),
        Some(CompressionTriggerReason::ThresholdExceeded.as_str())
    );
    assert!(decision
        .compressed_block
        .as_deref()
        .expect("compressed block")
        .contains("Earlier transcript context"));
}

#[test]
fn deterministic_compressor_does_not_trigger_at_inline_threshold() {
    let items = vec![
        transcript_item(1, TranscriptItemRole::User, "turn-1"),
        transcript_item(2, TranscriptItemRole::Assistant, "reply-1"),
        transcript_item(3, TranscriptItemRole::User, "turn-2"),
        transcript_item(4, TranscriptItemRole::Assistant, "reply-2"),
    ];

    let policy = ContextCompressionPolicy::for_p4_m2();
    let decision = compress_transcript_for_context(&items, &policy);

    assert!(decision.compressed_block.is_none());
    assert!(decision.compression_reason.is_none());
    assert_eq!(decision.tail_items.len(), 4);
    assert_eq!(decision.source_event_count, 0);
}

fn transcript_item(sequence_no: i64, role: TranscriptItemRole, text: &str) -> TranscriptItem {
    TranscriptItem {
        sequence_no,
        role,
        text: text.to_owned(),
        source_event_type: match text.starts_with("reply") {
            true => "AssistantTurnCompleted".to_owned(),
            false => "UserPromptSubmitted".to_owned(),
        },
        recorded_at: OffsetDateTime::UNIX_EPOCH,
    }
}
