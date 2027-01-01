use anyhow::{Context, Result};
use zen_agent_domain::{FrontierProjectionPayloadV1, SessionContextProjectionRecord};
use zen_agent_ports::{
    SessionProjectionPayloadEncoding, SessionProjectionRowEnvelope, SessionProjectionRowToken,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayProjectionPayload {
    LegacyTranscript(String),
    DeterministicFrontierJson(zen_agent_domain::FrontierProjectionPayloadV1),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayProjectionDecodeStatus {
    Absent,
    Decoded {
        token: SessionProjectionRowToken,
        payload: ReplayProjectionPayload,
        source_first_sequence_no: i64,
        source_event_count: usize,
    },
    Quarantined {
        token: SessionProjectionRowToken,
        reason_code: &'static str,
    },
}

pub fn decode_replay_projection(
    envelope: Option<SessionProjectionRowEnvelope>,
) -> Result<ReplayProjectionDecodeStatus> {
    let Some(envelope) = envelope else {
        return Ok(ReplayProjectionDecodeStatus::Absent);
    };
    envelope.validate_metadata()?;
    let source_first_sequence_no = envelope.source_first_sequence_no;
    let source_event_count = envelope.source_event_count;
    let token = envelope.token.clone();
    match envelope.payload_encoding {
        SessionProjectionPayloadEncoding::LegacyTranscriptV0190 => {
            anyhow::ensure!(
                envelope.compression_reason != "deterministic_frontier_v1"
                    && !envelope.encoded_payload.trim().is_empty()
                    && usize::try_from(
                        envelope.source_last_sequence_no - source_first_sequence_no + 1
                    )
                    .ok()
                    .is_some_and(|span| source_event_count <= span),
                "invalid legacy projection"
            );
            Ok(ReplayProjectionDecodeStatus::Decoded {
                token,
                payload: ReplayProjectionPayload::LegacyTranscript(envelope.encoded_payload),
                source_first_sequence_no,
                source_event_count,
            })
        }
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1 => {
            let record = SessionContextProjectionRecord::from(envelope);
            let Ok(payload) = FrontierProjectionPayloadV1::decode_record(&record) else {
                let reason_code = if serde_json::from_str::<FrontierProjectionPayloadV1>(
                    &record.compressed_transcript,
                )
                .is_err()
                {
                    "projection_payload_decode_failed"
                } else {
                    "projection_payload_validation_failed"
                };
                return Ok(ReplayProjectionDecodeStatus::Quarantined { token, reason_code });
            };
            Ok(ReplayProjectionDecodeStatus::Decoded {
                token,
                payload: ReplayProjectionPayload::DeterministicFrontierJson(payload),
                source_first_sequence_no,
                source_event_count,
            })
        }
    }
}

// Legacy readers can encounter a deterministic row after a workspace rollback.
// Never treat a malformed JSON projection as a verbatim transcript.
pub fn projection_is_readable(record: &SessionContextProjectionRecord, high_water: i64) -> bool {
    record.through_sequence_no <= high_water
        && record.validate().is_ok()
        && (record.compression_reason != "deterministic_frontier_v1"
            || FrontierProjectionPayloadV1::decode_record(record).is_ok())
}

pub async fn linked_frontier_checkpoint<P: zen_agent_ports::ContextProjectionStorePort + ?Sized>(
    store: &P,
    record: &SessionContextProjectionRecord,
) -> Result<zen_agent_domain::CompactionCheckpointRecord> {
    use zen_agent_ports::UnreadableSessionProjection;
    let checkpoint = store
        .get_frontier_checkpoint_by_projection_id(&record.projection_id)
        .await?
        .context(UnreadableSessionProjection)?;
    FrontierProjectionPayloadV1::validate_checkpoint(record, &checkpoint)
        .context(UnreadableSessionProjection)?;
    Ok(checkpoint)
}

#[cfg(test)]
mod tests {
    use super::{decode_replay_projection, ReplayProjectionDecodeStatus, ReplayProjectionPayload};
    use anyhow::Result;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        DeterministicFoldSummaryV1, FrontierFact, FrontierProjectionPayloadV1,
        SessionContextProjectionId, SessionId, SourceSequenceRange,
        FRONTIER_SUMMARY_SCHEMA_VERSION,
    };
    use zen_agent_ports::{
        SessionProjectionPayloadEncoding, SessionProjectionRowEnvelope, SessionProjectionRowToken,
    };

    fn envelope(
        encoding: SessionProjectionPayloadEncoding,
        payload: &str,
    ) -> SessionProjectionRowEnvelope {
        SessionProjectionRowEnvelope {
            token: SessionProjectionRowToken {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-1".to_owned(),
                projection_id: SessionContextProjectionId(Uuid::from_u128(2)),
                through_sequence_no: 8,
            },
            source_first_sequence_no: 1,
            source_last_sequence_no: 8,
            source_event_count: 8,
            compression_reason: match encoding {
                SessionProjectionPayloadEncoding::LegacyTranscriptV0190 => "threshold_exceeded",
                SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1 => {
                    "deterministic_frontier_v1"
                }
            }
            .to_owned(),
            payload_encoding: encoding,
            encoded_payload: payload.to_owned(),
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    fn deterministic_payload_json(schema_version: u16) -> Result<String> {
        let mut summary = DeterministicFoldSummaryV1::empty();
        summary.goal.push(FrontierFact {
            stable_key: "goal".to_owned(),
            value: "bounded replay".to_owned(),
            source_range: SourceSequenceRange::new(1, 8)?,
        });
        Ok(serde_json::to_string(&FrontierProjectionPayloadV1 {
            schema_version,
            source_first_sequence_no: 1,
            source_last_sequence_no: 8,
            source_event_count: 8,
            summary,
        })?)
    }

    #[test]
    fn absent_and_legacy_projection_decode_without_json_guessing() -> Result<()> {
        assert_eq!(
            decode_replay_projection(None)?,
            ReplayProjectionDecodeStatus::Absent
        );
        let decoded = decode_replay_projection(Some(envelope(
            SessionProjectionPayloadEncoding::LegacyTranscriptV0190,
            "not-json legacy transcript",
        )))?;
        assert!(matches!(
            decoded,
            ReplayProjectionDecodeStatus::Decoded {
                payload: ReplayProjectionPayload::LegacyTranscript(ref value),
                ..
            } if value == "not-json legacy transcript"
        ));
        Ok(())
    }

    #[test]
    fn malformed_deterministic_payload_is_quarantined_with_trusted_token() -> Result<()> {
        let envelope = envelope(
            SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
            "{malformed",
        );
        let expected_token = envelope.token.clone();
        let decoded = decode_replay_projection(Some(envelope))?;

        assert_eq!(
            decoded,
            ReplayProjectionDecodeStatus::Quarantined {
                token: expected_token,
                reason_code: "projection_payload_decode_failed",
            }
        );
        Ok(())
    }

    #[test]
    fn deterministic_json_decodes_and_invalid_metadata_fails_closed() -> Result<()> {
        let encoded = deterministic_payload_json(FRONTIER_SUMMARY_SCHEMA_VERSION)?;
        let decoded = decode_replay_projection(Some(envelope(
            SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
            &encoded,
        )))?;
        assert!(matches!(
            decoded,
            ReplayProjectionDecodeStatus::Decoded {
                payload: ReplayProjectionPayload::DeterministicFrontierJson(ref payload),
                ..
            } if payload.schema_version == FRONTIER_SUMMARY_SCHEMA_VERSION
        ));

        let mut invalid = envelope(
            SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
            "{malformed",
        );
        invalid.token.workspace_id = "  ".to_owned();
        assert!(decode_replay_projection(Some(invalid)).is_err());

        let mut invalid_frontier = envelope(
            SessionProjectionPayloadEncoding::LegacyTranscriptV0190,
            "legacy",
        );
        invalid_frontier.token.through_sequence_no = 0;
        assert!(decode_replay_projection(Some(invalid_frontier)).is_err());
        Ok(())
    }

    #[test]
    fn invalid_typed_schema_is_quarantined_with_the_trusted_row_token() -> Result<()> {
        let encoded = deterministic_payload_json(FRONTIER_SUMMARY_SCHEMA_VERSION + 1)?;
        let envelope = envelope(
            SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
            &encoded,
        );
        let expected_token = envelope.token.clone();
        assert_eq!(
            decode_replay_projection(Some(envelope))?,
            ReplayProjectionDecodeStatus::Quarantined {
                token: expected_token,
                reason_code: "projection_payload_validation_failed",
            }
        );
        Ok(())
    }
}

#[cfg(test)]
mod resilience_tests {
    use super::{decode_replay_projection, ReplayProjectionDecodeStatus};
    use anyhow::Result;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{SessionContextProjectionId, SessionId};
    use zen_agent_ports::{
        SessionProjectionPayloadEncoding, SessionProjectionRowEnvelope, SessionProjectionRowToken,
    };

    #[test]
    fn malformed_projection_payload_is_quarantined_without_guessing() -> Result<()> {
        resilience_fixture::assert_malformed_quarantine()
    }

    mod resilience_fixture {
        use super::*;

        pub fn assert_malformed_quarantine() -> Result<()> {
            let decoded = decode_replay_projection(Some(SessionProjectionRowEnvelope {
                token: SessionProjectionRowToken {
                    session_id: session_id(),
                    workspace_id: workspace_id(),
                    projection_id: SessionContextProjectionId(Uuid::from_u128(90)),
                    through_sequence_no: 4,
                },
                source_first_sequence_no: 1,
                source_last_sequence_no: 4,
                source_event_count: 4,
                compression_reason: "deterministic_frontier_v1".to_owned(),
                payload_encoding: SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
                encoded_payload: "{malformed".to_owned(),
                created_at: fixed_time(4),
                updated_at: fixed_time(4),
            }))?;
            assert!(matches!(
                decoded,
                ReplayProjectionDecodeStatus::Quarantined {
                    reason_code: "projection_payload_decode_failed",
                    ..
                }
            ));
            Ok(())
        }

        fn session_id() -> SessionId {
            SessionId(Uuid::from_u128(1))
        }

        fn workspace_id() -> String {
            "workspace-m5".to_owned()
        }

        fn fixed_time(ordinal: i64) -> OffsetDateTime {
            OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(ordinal)
        }
    }
}
