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

#[cfg(test)]
mod tests {
    use super::materialize_frontier_candidate;
    use anyhow::Result;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        CompactionCheckpointId, DeterministicFoldSummaryV1, FrontierBaseIdentity,
        FrontierCandidateDraft, FrontierCheckpointDelta, FrontierDecisionEvidence, FrontierFact,
        FrontierMaterializationIdentity, FrontierProjectionPayloadV1, ModelMessage,
        SessionContextProjectionId, SessionId, SourceSequenceRange,
        FRONTIER_SUMMARY_SCHEMA_VERSION,
    };

    fn validated_candidate_fixture() -> Result<FrontierCandidateDraft> {
        let mut summary = DeterministicFoldSummaryV1::empty();
        summary.goal.push(FrontierFact {
            stable_key: "goal".to_owned(),
            value: "bounded frontier".to_owned(),
            source_range: SourceSequenceRange::new(1, 4)?,
        });
        let payload = FrontierProjectionPayloadV1 {
            schema_version: FRONTIER_SUMMARY_SCHEMA_VERSION,
            source_first_sequence_no: 1,
            source_last_sequence_no: 4,
            source_event_count: 4,
            summary,
        };
        let encoded_projection = serde_json::to_string(&payload)?;
        let projection_bytes = encoded_projection.len();
        let draft = FrontierCandidateDraft {
            base: FrontierBaseIdentity::Absent {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                bootstrap_start_sequence_no: 1,
            },
            projection_payload: payload,
            encoded_projection,
            checkpoint_delta: FrontierCheckpointDelta {
                source_range: SourceSequenceRange::new(1, 4)?,
                source_event_count: 4,
            },
            candidate_messages: vec![ModelMessage::system("frontier")],
            evidence: FrontierDecisionEvidence {
                policy_revision: 1,
                persisted_frontier: None,
                candidate_frontier: Some(4),
                selected_range: Some(SourceSequenceRange::new(1, 4)?),
                protected_floor: None,
                selected_frame_count: 2,
                selected_input_bytes: projection_bytes + 1_000,
                selected_input_units: 500,
                before_request_bytes: 2_000,
                before_request_units: 700,
                after_request_bytes: Some(1_000),
                after_request_units: Some(400),
                remaining_replay_units: 100,
                summary_bytes: 200,
                summary_units: 50,
                projection_bytes,
                projection_units: 100,
            },
        };
        draft.validate()?;
        Ok(draft)
    }

    fn present_candidate_fixture() -> Result<FrontierCandidateDraft> {
        let mut draft = validated_candidate_fixture()?;
        draft.base = FrontierBaseIdentity::Present {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m2".to_owned(),
            projection_id: SessionContextProjectionId(Uuid::from_u128(2)),
            through_sequence_no: 2,
            source_first_sequence_no: 1,
            source_event_count: 2,
        };
        draft.checkpoint_delta = FrontierCheckpointDelta {
            source_range: SourceSequenceRange::new(3, 4)?,
            source_event_count: 2,
        };
        draft.evidence.persisted_frontier = Some(2);
        draft.evidence.selected_range = Some(SourceSequenceRange::new(3, 4)?);
        draft.validate()?;
        Ok(draft)
    }

    #[test]
    fn materialization_uses_only_supplied_ids_and_one_clock_snapshot() -> Result<()> {
        let draft = validated_candidate_fixture()?;
        let projection_id = SessionContextProjectionId(Uuid::from_u128(11));
        let checkpoint_id = CompactionCheckpointId(Uuid::from_u128(12));
        let observed_at = OffsetDateTime::from_unix_timestamp(1_800_000_000)?;
        let first = materialize_frontier_candidate(
            draft.clone(),
            FrontierMaterializationIdentity {
                projection_id: projection_id.clone(),
                checkpoint_id: checkpoint_id.clone(),
                observed_at,
            },
        )?;
        let second = materialize_frontier_candidate(
            draft,
            FrontierMaterializationIdentity {
                projection_id: projection_id.clone(),
                checkpoint_id: checkpoint_id.clone(),
                observed_at,
            },
        )?;
        assert_eq!(first, second);
        assert_eq!(first.projection.projection_id, projection_id);
        assert_eq!(first.projection.created_at, observed_at);
        assert_eq!(first.projection.updated_at, observed_at);
        assert_eq!(first.checkpoint.evidence.checkpoint_id, checkpoint_id);
        assert_eq!(first.checkpoint.evidence.created_at, observed_at);
        assert_eq!(
            first.checkpoint.evidence.source_projection_id,
            Some(first.projection.projection_id.0.to_string())
        );
        Ok(())
    }

    #[test]
    fn absent_and_present_materialization_preserve_exact_linkage_and_measurement_kinds(
    ) -> Result<()> {
        for (ordinal, draft) in [validated_candidate_fixture()?, present_candidate_fixture()?]
            .into_iter()
            .enumerate()
        {
            let projection_id = SessionContextProjectionId(Uuid::from_u128(100 + ordinal as u128));
            let checkpoint_id = CompactionCheckpointId(Uuid::from_u128(200 + ordinal as u128));
            let output = materialize_frontier_candidate(
                draft.clone(),
                FrontierMaterializationIdentity {
                    projection_id: projection_id.clone(),
                    checkpoint_id: checkpoint_id.clone(),
                    observed_at: OffsetDateTime::UNIX_EPOCH,
                },
            )?;
            assert_eq!(output.projection.session_id, SessionId(Uuid::from_u128(1)));
            assert_eq!(output.projection.workspace_id, "workspace-m2");
            assert_eq!(output.projection.through_sequence_no, 4);
            assert_eq!(output.projection.source_first_sequence_no, 1);
            assert_eq!(output.projection.source_event_count, 4);
            assert_eq!(output.checkpoint.evidence.checkpoint_id, checkpoint_id);
            assert_eq!(
                output.checkpoint.evidence.source_sequence_start,
                draft.checkpoint_delta.source_range.start
            );
            assert_eq!(output.checkpoint.evidence.source_sequence_end, 4);
            assert_eq!(
                output.checkpoint.evidence.input_bytes,
                draft.evidence.selected_input_bytes
            );
            assert_eq!(
                output.checkpoint.evidence.output_bytes,
                draft.evidence.projection_bytes
            );
            assert_eq!(
                output.checkpoint.evidence.input_units,
                draft.evidence.selected_input_units as usize
            );
            assert_eq!(
                output.checkpoint.evidence.output_units,
                draft.evidence.projection_units as usize
            );
            assert_eq!(
                output.checkpoint.evidence.source_projection_id,
                Some(projection_id.0.to_string())
            );
        }
        Ok(())
    }

    #[test]
    fn invalid_or_noncanonical_drafts_fail_before_records_are_returned() -> Result<()> {
        let identity = || FrontierMaterializationIdentity {
            projection_id: SessionContextProjectionId(Uuid::from_u128(11)),
            checkpoint_id: CompactionCheckpointId(Uuid::from_u128(12)),
            observed_at: OffsetDateTime::UNIX_EPOCH,
        };

        let mut noncanonical = validated_candidate_fixture()?;
        noncanonical.encoded_projection.push(' ');
        assert!(materialize_frontier_candidate(noncanonical, identity()).is_err());

        let mut byte_mismatch = validated_candidate_fixture()?;
        byte_mismatch.evidence.projection_bytes += 1;
        assert!(materialize_frontier_candidate(byte_mismatch, identity()).is_err());

        let mut blank_workspace = validated_candidate_fixture()?;
        if let FrontierBaseIdentity::Absent { workspace_id, .. } = &mut blank_workspace.base {
            workspace_id.clear();
        }
        assert!(materialize_frontier_candidate(blank_workspace, identity()).is_err());

        let output = materialize_frontier_candidate(validated_candidate_fixture()?, identity())?;
        assert!(output
            .projection
            .compressed_transcript
            .contains("\"schema_version\":1"));
        for forbidden in ["authorization:", "raw_tool_payload", "secret="] {
            assert!(!output.projection.compressed_transcript.contains(forbidden));
        }
        Ok(())
    }
}
