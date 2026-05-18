use time::OffsetDateTime;
use zen_agent_domain::{
    MemoryEvidenceChunk, MemoryEvidenceChunkId, MemoryEvidenceIngestBatch,
    MemoryEvidenceLifecycleState, MemoryEvidenceProvenance, MemoryEvidenceReviewState,
    MemoryEvidenceSourceKind, MemoryEvidenceSourceLink, SessionId, TaskId,
};

pub(crate) const MEMORY_EVIDENCE_NORMALIZATION_VERSION: &str = "v0.5.3-m3-norm-v1";
pub(crate) const MEMORY_EVIDENCE_CHUNK_MAX_BYTES: usize = 1200;

pub(crate) fn canonicalize_memory_evidence_text(source_text: &str) -> String {
    let mut out = String::new();
    let mut blank_count = 0usize;
    for line in source_text.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank_count += 1;
            if blank_count <= 2 {
                out.push('\n');
            }
            continue;
        }
        blank_count = 0;
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(line);
    }
    out.trim().to_owned()
}

pub(crate) fn chunk_memory_evidence_text(normalized: &str, max_bytes: usize) -> Vec<String> {
    if normalized.trim().is_empty() {
        return Vec::new();
    }
    let max_bytes = max_bytes.max(1);
    let mut chunks = Vec::new();
    let mut current = String::new();
    for line in normalized.lines() {
        let separator = if current.is_empty() { 0 } else { 1 };
        if !current.is_empty() && current.len() + separator + line.len() > max_bytes {
            chunks.push(current);
            current = String::new();
        }
        if line.len() > max_bytes {
            if !current.is_empty() {
                chunks.push(current);
                current = String::new();
            }
            let mut segment = String::new();
            for ch in line.chars() {
                if segment.len() + ch.len_utf8() > max_bytes {
                    chunks.push(segment);
                    segment = String::new();
                }
                segment.push(ch);
            }
            if !segment.is_empty() {
                current = segment;
            }
            continue;
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_memory_evidence_ingest_batch(
    workspace_id: &str,
    source_text: &str,
    source_kind: MemoryEvidenceSourceKind,
    source_identity: String,
    source_session_id: Option<SessionId>,
    source_task_id: Option<TaskId>,
    source_goal_id: Option<String>,
    source_tool_call_id: Option<String>,
    source_channel_id: Option<String>,
    source_runtime_event_id: Option<String>,
    score: u8,
    now: OffsetDateTime,
) -> anyhow::Result<MemoryEvidenceIngestBatch> {
    let normalized = canonicalize_memory_evidence_text(source_text);
    let chunks = chunk_memory_evidence_text(&normalized, MEMORY_EVIDENCE_CHUNK_MAX_BYTES);
    let lifecycle = if chunks.is_empty() {
        MemoryEvidenceLifecycleState::Dropped
    } else {
        MemoryEvidenceLifecycleState::Admitted
    };
    let chunk_texts = if chunks.is_empty() {
        vec!["[dropped empty memory evidence source]".to_owned()]
    } else {
        chunks
    };
    let mut evidence_chunks = Vec::with_capacity(chunk_texts.len());
    let mut source_links = Vec::with_capacity(chunk_texts.len());
    for (index, chunk_text) in chunk_texts.into_iter().enumerate() {
        let chunk_index = index as u32;
        let chunk_id = MemoryEvidenceChunkId::from_content_address(
            &chunk_text,
            source_kind.as_str(),
            &source_identity,
            chunk_index,
            MEMORY_EVIDENCE_NORMALIZATION_VERSION,
        );
        let provenance = MemoryEvidenceProvenance {
            source_kind: source_kind.clone(),
            source_identity: source_identity.clone(),
            source_session_id: source_session_id.clone(),
            source_task_id: source_task_id.clone(),
            source_goal_id: source_goal_id.clone(),
            source_tool_call_id: source_tool_call_id.clone(),
            source_channel_id: source_channel_id.clone(),
            source_runtime_event_id: source_runtime_event_id.clone(),
            captured_at: now,
            normalization_version: MEMORY_EVIDENCE_NORMALIZATION_VERSION.to_owned(),
        };
        let mut chunk = MemoryEvidenceChunk::new(
            chunk_id.clone(),
            workspace_id,
            chunk_text,
            chunk_index,
            if matches!(lifecycle, MemoryEvidenceLifecycleState::Dropped) {
                0
            } else {
                score
            },
            lifecycle.clone(),
            MemoryEvidenceReviewState::Accepted,
            provenance,
            now,
        )?;
        if matches!(chunk.lifecycle_state, MemoryEvidenceLifecycleState::Dropped) {
            chunk.drop_reason = Some("empty_or_noisy_source".to_owned());
        }
        evidence_chunks.push(chunk);
        source_links.push(MemoryEvidenceSourceLink {
            chunk_id,
            source_kind: source_kind.clone(),
            source_identity: source_identity.clone(),
            source_detail_json: serde_json::json!({
                "normalization_version": MEMORY_EVIDENCE_NORMALIZATION_VERSION,
                "source_identity": source_identity,
            })
            .to_string(),
            created_at: now,
        });
    }

    Ok(MemoryEvidenceIngestBatch {
        workspace_id: workspace_id.to_owned(),
        chunks: evidence_chunks,
        source_links,
        created_at: now,
    })
}
