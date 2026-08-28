use anyhow::Result;
use zen_agent_ports::{
    SessionProjectionPayloadEncoding, SessionProjectionRowEnvelope, SessionProjectionRowToken,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayProjectionPayload {
    LegacyTranscript(String),
    DeterministicFrontierJson(serde_json::Value),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayProjectionDecodeStatus {
    Absent,
    Decoded {
        token: SessionProjectionRowToken,
        payload: ReplayProjectionPayload,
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
    let token = envelope.token;
    match envelope.payload_encoding {
        SessionProjectionPayloadEncoding::LegacyTranscriptV0190 => {
            Ok(ReplayProjectionDecodeStatus::Decoded {
                token,
                payload: ReplayProjectionPayload::LegacyTranscript(envelope.encoded_payload),
            })
        }
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1 => {
            match serde_json::from_str(&envelope.encoded_payload) {
                Ok(payload) => Ok(ReplayProjectionDecodeStatus::Decoded {
                    token,
                    payload: ReplayProjectionPayload::DeterministicFrontierJson(payload),
                }),
                Err(_) => Ok(ReplayProjectionDecodeStatus::Quarantined {
                    token,
                    reason_code: "projection_payload_decode_failed",
                }),
            }
        }
    }
}
