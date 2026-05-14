use zen_agent_domain::{CompressionTriggerReason, TranscriptItem};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextCompressionPolicy {
    pub max_inline_transcript_items: usize,
    pub tail_items: usize,
    pub max_chars_per_item: usize,
}

impl ContextCompressionPolicy {
    pub fn for_p4_m2() -> Self {
        Self {
            max_inline_transcript_items: 4,
            tail_items: 4,
            max_chars_per_item: 160,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextCompressionDecision {
    pub compressed_block: Option<String>,
    pub through_sequence_no: Option<i64>,
    pub source_first_sequence_no: Option<i64>,
    pub source_event_count: usize,
    pub compression_reason: Option<String>,
    pub tail_items: Vec<TranscriptItem>,
}

pub fn compress_transcript_for_context(
    items: &[TranscriptItem],
    policy: &ContextCompressionPolicy,
) -> ContextCompressionDecision {
    if items.len() <= policy.max_inline_transcript_items {
        return ContextCompressionDecision {
            compressed_block: None,
            through_sequence_no: None,
            source_first_sequence_no: None,
            source_event_count: 0,
            compression_reason: None,
            tail_items: items.to_vec(),
        };
    }

    let tail_len = policy.tail_items.min(items.len());
    let split_at = items.len() - tail_len;
    let head = &items[..split_at];
    let tail_items = items[split_at..].to_vec();

    let mut compressed_block = String::from("COMPRESSED CONTEXT\nEarlier transcript context:\n");
    for item in head {
        let text = truncate_chars(&item.text, policy.max_chars_per_item);
        compressed_block.push_str("- ");
        compressed_block.push_str(item.role.as_str());
        compressed_block.push_str(": ");
        compressed_block.push_str(&text);
        compressed_block.push('\n');
    }

    ContextCompressionDecision {
        compressed_block: Some(compressed_block),
        through_sequence_no: head.last().map(|item| item.sequence_no),
        source_first_sequence_no: head.first().map(|item| item.sequence_no),
        source_event_count: head.len(),
        compression_reason: Some(
            CompressionTriggerReason::ThresholdExceeded
                .as_str()
                .to_owned(),
        ),
        tail_items,
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }

    let truncated: String = text.chars().take(max_chars).collect();
    format!("{truncated}...")
}
