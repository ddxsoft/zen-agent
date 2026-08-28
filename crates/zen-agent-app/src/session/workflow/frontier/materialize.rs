use anyhow::{bail, Result};
use zen_agent_domain::{
    CompactionCheckpointEvidence, CompactionCheckpointRecord, CompressionLayer,
    FrontierCandidateDraft, FrontierMaterializationIdentity, SessionContextProjectionRecord,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedFrontierCandidate {
    pub projection: SessionContextProjectionRecord,
    pub checkpoint: CompactionCheckpointRecord,
}

#[doc(hidden)]
pub fn materialize_frontier_candidate(
    draft: FrontierCandidateDraft,
    identity: FrontierMaterializationIdentity,
) -> Result<MaterializedFrontierCandidate> {
    draft.validate()?;
    let canonical_projection = serde_json::to_string(&draft.projection_payload)?;
    if canonical_projection != draft.encoded_projection {
        bail!("frontier materialization projection is not canonical");
    }
    if canonical_projection.len() != draft.evidence.projection_bytes {
        bail!("frontier materialization projection byte count mismatch");
    }
    let (session_id, workspace_id) = draft.base.session_workspace();
    let session_id = session_id.clone();
    let candidate_frontier = draft.projection_payload.source_last_sequence_no;
    if draft.checkpoint_delta.source_range.end != candidate_frontier {
        bail!("frontier materialization delta mismatch");
    }
    let source_projection_id = identity.projection_id.0.to_string();
    let projection = SessionContextProjectionRecord {
        projection_id: identity.projection_id,
        session_id: session_id.clone(),
        workspace_id: workspace_id.to_owned(),
        through_sequence_no: candidate_frontier,
        source_first_sequence_no: draft.projection_payload.source_first_sequence_no,
        source_last_sequence_no: candidate_frontier,
        source_event_count: draft.projection_payload.source_event_count,
        compression_reason: "deterministic_frontier_v1".to_owned(),
        compressed_transcript: draft.encoded_projection,
        created_at: identity.observed_at,
        updated_at: identity.observed_at,
    };
    let checkpoint = CompactionCheckpointRecord {
        evidence: CompactionCheckpointEvidence {
            checkpoint_id: identity.checkpoint_id,
            session_id,
            layer: CompressionLayer::PromptReplay,
            trigger_reason: "deterministic_frontier_v1".to_owned(),
            source_sequence_start: draft.checkpoint_delta.source_range.start,
            source_sequence_end: draft.checkpoint_delta.source_range.end,
            input_bytes: draft.evidence.selected_input_bytes,
            output_bytes: draft.evidence.projection_bytes,
            input_units: draft.evidence.selected_input_units as usize,
            output_units: draft.evidence.projection_units as usize,
            retention_policy: "frontier_summary_v1".to_owned(),
            dropped_policy: "folded_contiguous_prefix".to_owned(),
            created_at: identity.observed_at,
            source_projection_id: Some(source_projection_id),
            retry_attempt_id: None,
        },
    };
    projection.validate()?;
    checkpoint.validate()?;
    Ok(MaterializedFrontierCandidate {
        projection,
        checkpoint,
    })
}
