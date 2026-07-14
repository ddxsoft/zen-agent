use std::fmt::Write as _;

use anyhow::{anyhow, Result};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zen_agent_domain::{ChannelId, ChannelPairingChallengeId, ChannelPairingCode};

pub(crate) const PAIRING_CODE_ALPHABET: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_DOMAIN: &[u8] = b"zen-agent/channel-pairing/code/v1\0";
const VERIFY_DOMAIN: &[u8] = b"zen-agent/channel-pairing/verify/v1\0";

type HmacSha256 = Hmac<Sha256>;

pub(crate) struct PairingMaterial {
    pub code: ChannelPairingCode,
    pub code_digest: String,
}

impl std::fmt::Debug for PairingMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingMaterial([REDACTED])")
    }
}

pub(crate) fn derive_pairing_material(
    key: &[u8],
    challenge_id: &ChannelPairingChallengeId,
    channel_id: &ChannelId,
    external_user_id: &str,
    external_thread_id: &str,
) -> Result<PairingMaterial> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|_| anyhow!("channel pairing derivation key is invalid"))?;
    mac.update(CODE_DOMAIN);
    mac.update(challenge_id.0.as_bytes());
    mac.update(channel_id.0.as_bytes());
    update_length_prefixed(&mut mac, external_user_id.as_bytes())?;
    update_length_prefixed(&mut mac, external_thread_id.as_bytes())?;
    let output = mac.finalize().into_bytes();
    let bits = output[..5]
        .iter()
        .fold(0_u64, |acc, byte| (acc << 8) | u64::from(*byte));
    let alphabet = PAIRING_CODE_ALPHABET.as_bytes();
    let code_text: String = (0..8)
        .map(|index| {
            let shift = 35 - index * 5;
            alphabet[((bits >> shift) & 0x1f) as usize] as char
        })
        .collect();
    let code = ChannelPairingCode::parse(&code_text)?;
    let code_digest = digest_pairing_candidate(key, &code)?;
    Ok(PairingMaterial { code, code_digest })
}

pub(crate) fn digest_pairing_candidate(key: &[u8], code: &ChannelPairingCode) -> Result<String> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|_| anyhow!("channel pairing verification key is invalid"))?;
    mac.update(VERIFY_DOMAIN);
    mac.update(code.expose_for_verification().as_bytes());
    let output = mac.finalize().into_bytes();
    let mut digest = String::with_capacity("hmac-sha256:".len() + output.len() * 2);
    digest.push_str("hmac-sha256:");
    for byte in output {
        write!(&mut digest, "{byte:02x}").expect("writing to String cannot fail");
    }
    Ok(digest)
}

fn update_length_prefixed(mac: &mut HmacSha256, value: &[u8]) -> Result<()> {
    let len = u32::try_from(value.len())
        .map_err(|_| anyhow!("channel pairing scope component is too large"))?;
    mac.update(&len.to_be_bytes());
    mac.update(value);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairingIssueDisposition {
    Disabled,
    Unavailable,
    Issued,
    Reused,
}

#[derive(Debug, Clone)]
pub(crate) struct PairingIssueResult {
    pub disposition: PairingIssueDisposition,
    pub snapshot: Option<crate::channel::snapshot::ChannelPairingSnapshot>,
}

impl PairingIssueResult {
    fn without_snapshot(disposition: PairingIssueDisposition) -> Self {
        Self {
            disposition,
            snapshot: None,
        }
    }
}

pub(crate) async fn issue_or_reuse_pairing_challenge(
    channels: &dyn zen_agent_ports::ChannelStorePort,
    pairings: &dyn zen_agent_ports::ChannelPairingStorePort,
    credentials: Option<&dyn zen_agent_ports::CredentialPoolPort>,
    sessions: &dyn crate::app::contracts::ChannelSessionResolver,
    channel: &zen_agent_domain::Channel,
    identity_binding: &zen_agent_domain::ChannelIdentityBinding,
    existing_thread: Option<&zen_agent_domain::ChannelThreadBinding>,
    trace: &crate::channel::workflow::trace::ChannelTraceContext,
    external_thread_id: &str,
    now: time::OffsetDateTime,
) -> Result<PairingIssueResult> {
    use uuid::Uuid;
    use zen_agent_domain::{
        ChannelDeliveryPurpose, ChannelIdentityBindingState, ChannelPairingChallenge,
        ChannelPairingChallengeId, ChannelPairingState, ChannelThreadBinding,
        ChannelThreadBindingState, CredentialReference,
    };
    use zen_agent_ports::{ChannelPairingDeliveryEnqueueRequest, CredentialLookupRequest};

    if !channel.pairing_policy.enabled {
        return Ok(PairingIssueResult::without_snapshot(
            PairingIssueDisposition::Disabled,
        ));
    }
    let Some(channel_trace_id) = trace.channel_trace_id.clone() else {
        return Ok(PairingIssueResult::without_snapshot(
            PairingIssueDisposition::Unavailable,
        ));
    };
    if trace.degraded_marker.is_some()
        || identity_binding.state != ChannelIdentityBindingState::ReviewNeeded
    {
        return Ok(PairingIssueResult::without_snapshot(
            PairingIssueDisposition::Unavailable,
        ));
    }

    let thread = if let Some(thread) = existing_thread {
        if thread.state != ChannelThreadBindingState::ReviewNeeded {
            return Ok(PairingIssueResult::without_snapshot(
                PairingIssueDisposition::Unavailable,
            ));
        }
        thread.clone()
    } else {
        let session = sessions.create_channel_session().await?;
        channels
            .upsert_thread_binding(ChannelThreadBinding::review_needed(
                Uuid::new_v4(),
                channel.channel_id.clone(),
                external_thread_id,
                session.session_id,
                &identity_binding.workspace_id,
                now,
            ))
            .await?
    };

    let credentials =
        credentials.ok_or_else(|| anyhow!("channel pairing credential pool unavailable"))?;
    let key_ref = channel
        .pairing_policy
        .code_derivation_key_ref
        .as_deref()
        .ok_or_else(|| anyhow!("channel pairing credential reference missing"))?;
    let secret = credentials
        .resolve_secret(CredentialLookupRequest {
            credential_ref: CredentialReference::new(key_ref.to_owned())?,
        })
        .await?;
    let key = secret.expose().as_bytes();

    if let Some(existing) = pairings
        .get_active_pairing_challenge(
            &channel.channel_id,
            &identity_binding.external_user_id,
            external_thread_id,
            now,
        )
        .await?
    {
        let material = derive_pairing_material(
            key,
            &existing.pairing_challenge_id,
            &channel.channel_id,
            &identity_binding.external_user_id,
            external_thread_id,
        )?;
        if constant_time_digest_eq(&material.code_digest, &existing.code_digest) {
            drop(material.code);
            let queued = pairings
                .enqueue_pairing_delivery(ChannelPairingDeliveryEnqueueRequest {
                    pairing_challenge_id: existing.pairing_challenge_id.clone(),
                    channel_trace_id: existing.channel_trace_id.clone(),
                    channel_id: channel.channel_id.clone(),
                    thread_binding_id: thread.thread_binding_id.clone(),
                    delivery_purpose: ChannelDeliveryPurpose::PairingChallenge,
                    template_key: "channel_pairing_challenge_v1".to_owned(),
                    now,
                })
                .await?;
            return Ok(PairingIssueResult {
                disposition: PairingIssueDisposition::Reused,
                snapshot: Some(crate::channel::snapshot::build_channel_pairing_snapshot(
                    &channel.adapter_id,
                    &existing,
                    None,
                    Some(&queued.egress_event.egress_event_id.0.to_string()),
                    Some(&queued.delivery_attempt.delivery_attempt_id.0.to_string()),
                )?),
            });
        }
        drop(material.code);
        pairings
            .expire_pairing_challenge(&existing.pairing_challenge_id, now)
            .await?;
    }

    let proposed_id = ChannelPairingChallengeId(Uuid::new_v4());
    let material = derive_pairing_material(
        key,
        &proposed_id,
        &channel.channel_id,
        &identity_binding.external_user_id,
        external_thread_id,
    )?;
    let code_digest = material.code_digest;
    drop(material.code);
    let proposed = ChannelPairingChallenge {
        pairing_challenge_id: proposed_id.clone(),
        channel_trace_id: channel_trace_id.clone(),
        channel_id: channel.channel_id.clone(),
        external_user_id: identity_binding.external_user_id.clone(),
        external_thread_id: external_thread_id.to_owned(),
        identity_binding_id: Some(identity_binding.identity_binding_id.clone()),
        thread_binding_id: Some(thread.thread_binding_id.clone()),
        code_digest,
        code_derivation_key_ref: key_ref.to_owned(),
        state: ChannelPairingState::Pending,
        attempt_count: 0,
        max_attempts: channel.pairing_policy.max_attempts,
        expires_at: now + time::Duration::seconds(i64::from(channel.pairing_policy.ttl_seconds)),
        created_at: now,
        consumed_at: None,
    };
    let stored = pairings.create_or_reuse_pairing_challenge(proposed).await?;
    let reused = stored.pairing_challenge_id != proposed_id;
    let queued = pairings
        .enqueue_pairing_delivery(ChannelPairingDeliveryEnqueueRequest {
            pairing_challenge_id: stored.pairing_challenge_id.clone(),
            channel_trace_id: stored.channel_trace_id.clone(),
            channel_id: stored.channel_id.clone(),
            thread_binding_id: thread.thread_binding_id,
            delivery_purpose: ChannelDeliveryPurpose::PairingChallenge,
            template_key: "channel_pairing_challenge_v1".to_owned(),
            now,
        })
        .await?;
    Ok(PairingIssueResult {
        disposition: if reused {
            PairingIssueDisposition::Reused
        } else {
            PairingIssueDisposition::Issued
        },
        snapshot: Some(crate::channel::snapshot::build_channel_pairing_snapshot(
            &channel.adapter_id,
            &stored,
            None,
            Some(&queued.egress_event.egress_event_id.0.to_string()),
            Some(&queued.delivery_attempt.delivery_attempt_id.0.to_string()),
        )?),
    })
}

fn constant_time_digest_eq(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.as_bytes()
        .iter()
        .zip(right.as_bytes())
        .fold(0_u8, |difference, (left, right)| {
            difference | (left ^ right)
        })
        == 0
}

pub(crate) async fn configure_channel_pairing(
    channels: &dyn zen_agent_ports::ChannelStorePort,
    request: crate::channel::api::ConfigureChannelPairingRequest,
) -> Result<crate::channel::snapshot::ChannelSnapshot> {
    request.policy.validate()?;
    let channel = channels
        .get_channel_by_adapter_id(&request.adapter_id)
        .await?
        .ok_or_else(|| anyhow!("channel not found: {}", request.adapter_id))?;
    let updated = channels
        .update_channel_pairing_policy(&channel.channel_id, request.policy)
        .await?
        .ok_or_else(|| anyhow!("channel disappeared during pairing configuration"))?;
    Ok(crate::app::services::channel::build_channel_snapshot(
        updated,
    ))
}

pub(crate) async fn list_channel_pairing_challenges(
    channels: &dyn zen_agent_ports::ChannelStorePort,
    pairings: &dyn zen_agent_ports::ChannelPairingStorePort,
    adapter_id: Option<&str>,
    limit: usize,
) -> Result<Vec<crate::channel::snapshot::ChannelPairingSnapshot>> {
    let channel = match adapter_id {
        Some(adapter_id) => channels.get_channel_by_adapter_id(adapter_id).await?,
        None => None,
    };
    if adapter_id.is_some() && channel.is_none() {
        return Ok(Vec::new());
    }
    let challenges = pairings
        .list_pairing_challenges(
            channel.as_ref().map(|value| &value.channel_id),
            limit.clamp(1, 100),
        )
        .await?;
    let mut snapshots = Vec::with_capacity(challenges.len());
    for challenge in challenges {
        let adapter_id = if let Some(channel) = channel.as_ref() {
            channel.adapter_id.clone()
        } else {
            channels
                .get_channel(&challenge.channel_id)
                .await?
                .map(|value| value.adapter_id)
                .unwrap_or_default()
        };
        snapshots.push(crate::channel::snapshot::build_channel_pairing_snapshot(
            &adapter_id,
            &challenge,
            None,
            None,
            None,
        )?);
    }
    Ok(snapshots)
}

pub(crate) async fn submit_channel_pairing(
    channels: &dyn zen_agent_ports::ChannelStorePort,
    pairings: &dyn zen_agent_ports::ChannelPairingStorePort,
    credentials: Option<&dyn zen_agent_ports::CredentialPoolPort>,
    request: crate::channel::api::SubmitChannelPairingRequest,
) -> Result<crate::channel::snapshot::ChannelPairingSnapshot> {
    submit_channel_pairing_with_response_trace(channels, pairings, credentials, request, None).await
}

pub(crate) async fn submit_channel_pairing_with_response_trace(
    channels: &dyn zen_agent_ports::ChannelStorePort,
    pairings: &dyn zen_agent_ports::ChannelPairingStorePort,
    credentials: Option<&dyn zen_agent_ports::CredentialPoolPort>,
    request: crate::channel::api::SubmitChannelPairingRequest,
    response_trace_id: Option<zen_agent_domain::ChannelTraceId>,
) -> Result<crate::channel::snapshot::ChannelPairingSnapshot> {
    use crate::channel::api::ChannelPairingAction;
    use uuid::Uuid;
    use zen_agent_domain::{
        ChannelDeliveryPurpose, ChannelPairingState, ChannelState, CredentialReference,
    };
    use zen_agent_ports::{
        ChannelPairingCompletionOutcome, ChannelPairingCompletionRequest,
        ChannelPairingDeliveryEnqueueRequest, CredentialLookupRequest,
    };

    let Some(channel) = channels
        .get_channel_by_adapter_id(&request.adapter_id)
        .await?
    else {
        return Ok(
            crate::channel::snapshot::build_unavailable_channel_pairing_snapshot(
                &request.adapter_id,
                &request.external_user_id,
                &request.external_thread_id,
                "pairing.scope_mismatch",
            ),
        );
    };
    if channel.state != ChannelState::Enabled || !channel.pairing_policy.enabled {
        return Ok(
            crate::channel::snapshot::build_unavailable_channel_pairing_snapshot(
                &request.adapter_id,
                &request.external_user_id,
                &request.external_thread_id,
                "pairing.disabled",
            ),
        );
    }
    let Some(challenge) = pairings
        .get_latest_pairing_challenge(
            &channel.channel_id,
            &request.external_user_id,
            &request.external_thread_id,
        )
        .await?
    else {
        return Ok(
            crate::channel::snapshot::build_unavailable_channel_pairing_snapshot(
                &request.adapter_id,
                &request.external_user_id,
                &request.external_thread_id,
                "pairing.scope_mismatch",
            ),
        );
    };
    let Some(credentials) = credentials else {
        let mut snapshot = crate::channel::snapshot::build_channel_pairing_snapshot(
            &channel.adapter_id,
            &challenge,
            None,
            None,
            None,
        )?;
        snapshot.disposition = "credential_unavailable".to_owned();
        snapshot.reason_code = "pairing.credential_unavailable".to_owned();
        return Ok(snapshot);
    };
    let secret = match credentials
        .resolve_secret(CredentialLookupRequest {
            credential_ref: CredentialReference::new(challenge.code_derivation_key_ref.clone())?,
        })
        .await
    {
        Ok(secret) => secret,
        Err(_) => {
            let mut snapshot = crate::channel::snapshot::build_channel_pairing_snapshot(
                &channel.adapter_id,
                &challenge,
                None,
                None,
                None,
            )?;
            snapshot.disposition = "credential_unavailable".to_owned();
            snapshot.reason_code = "pairing.credential_unavailable".to_owned();
            return Ok(snapshot);
        }
    };
    let material = derive_pairing_material(
        secret.expose().as_bytes(),
        &challenge.pairing_challenge_id,
        &challenge.channel_id,
        &challenge.external_user_id,
        &challenge.external_thread_id,
    )?;
    if !constant_time_digest_eq(&material.code_digest, &challenge.code_digest) {
        drop(material.code);
        let expired = pairings
            .expire_pairing_challenge(
                &challenge.pairing_challenge_id,
                time::OffsetDateTime::now_utc(),
            )
            .await?
            .unwrap_or(challenge);
        let mut snapshot = crate::channel::snapshot::build_channel_pairing_snapshot(
            &channel.adapter_id,
            &expired,
            None,
            None,
            None,
        )?;
        snapshot.disposition = "expired".to_owned();
        snapshot.reason_code = "pairing.expired".to_owned();
        return Ok(snapshot);
    }
    drop(material.code);
    let candidate_digest = digest_pairing_candidate(secret.expose().as_bytes(), &request.code)?;
    let requested_terminal_state = match request.action {
        ChannelPairingAction::Approve => ChannelPairingState::Approved,
        ChannelPairingAction::Reject => ChannelPairingState::Rejected,
    };
    let outcome = pairings
        .complete_pairing_challenge(ChannelPairingCompletionRequest {
            pairing_challenge_id: challenge.pairing_challenge_id.clone(),
            channel_id: challenge.channel_id.clone(),
            channel_trace_id: challenge.channel_trace_id.clone(),
            external_user_id: challenge.external_user_id.clone(),
            external_thread_id: challenge.external_thread_id.clone(),
            candidate_code_digest: candidate_digest,
            requested_terminal_state,
            binding_decision_id: zen_agent_domain::ChannelBindingDecisionId(Uuid::new_v4()),
            reason: match request.action {
                ChannelPairingAction::Approve => "self-service pairing approved".to_owned(),
                ChannelPairingAction::Reject => "self-service pairing rejected".to_owned(),
            },
            operator_id: "pairing:self-service".to_owned(),
            now: time::OffsetDateTime::now_utc(),
        })
        .await?;

    let (terminal, decision_id, disposition, reason_code, queue_result) = match outcome {
        ChannelPairingCompletionOutcome::Consumed {
            challenge,
            decision,
        } => (
            challenge,
            Some(decision.binding_decision_id.0.to_string()),
            match request.action {
                ChannelPairingAction::Approve => "approved",
                ChannelPairingAction::Reject => "rejected",
            },
            match request.action {
                ChannelPairingAction::Approve => "pairing.approved",
                ChannelPairingAction::Reject => "pairing.rejected",
            },
            true,
        ),
        ChannelPairingCompletionOutcome::AlreadyConsumed(challenge) => (
            challenge,
            None,
            "already_consumed",
            "pairing.already_consumed",
            true,
        ),
        ChannelPairingCompletionOutcome::Invalid { challenge, .. } => {
            (challenge, None, "invalid", "pairing.invalid", false)
        }
        ChannelPairingCompletionOutcome::Expired(challenge) => {
            (challenge, None, "expired", "pairing.expired", false)
        }
        ChannelPairingCompletionOutcome::Locked(challenge) => {
            (challenge, None, "locked", "pairing.locked", false)
        }
        ChannelPairingCompletionOutcome::ScopeMismatch(challenge) => (
            challenge,
            None,
            "scope_mismatch",
            "pairing.scope_mismatch",
            false,
        ),
    };
    let mut snapshot = crate::channel::snapshot::build_channel_pairing_snapshot(
        &channel.adapter_id,
        &terminal,
        decision_id.as_deref(),
        None,
        None,
    )?;
    snapshot.disposition = disposition.to_owned();
    snapshot.reason_code = reason_code.to_owned();
    if queue_result {
        let queue = match terminal.thread_binding_id.as_ref() {
            Some(thread_binding_id) => {
                pairings
                    .enqueue_pairing_delivery(ChannelPairingDeliveryEnqueueRequest {
                        pairing_challenge_id: terminal.pairing_challenge_id.clone(),
                        channel_trace_id: response_trace_id
                            .clone()
                            .unwrap_or_else(|| terminal.channel_trace_id.clone()),
                        channel_id: terminal.channel_id.clone(),
                        thread_binding_id: thread_binding_id.clone(),
                        delivery_purpose: ChannelDeliveryPurpose::PairingResult,
                        template_key: "channel_pairing_result_v1".to_owned(),
                        now: time::OffsetDateTime::now_utc(),
                    })
                    .await
            }
            None => Err(anyhow!("pairing terminal thread binding missing")),
        };
        match queue {
            Ok(queued) => {
                snapshot.egress_event_id = Some(queued.egress_event.egress_event_id.0.to_string());
                snapshot.delivery_attempt_id =
                    Some(queued.delivery_attempt.delivery_attempt_id.0.to_string());
            }
            Err(_) => snapshot.response_queue_failed = true,
        }
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn pairing_material_is_deterministic_separated_and_redacted() -> Result<()> {
        let key = b"task-3-fixed-pairing-key";
        let challenge_id =
            ChannelPairingChallengeId(Uuid::parse_str("11111111-2222-4333-8444-555555555555")?);
        let channel_id = ChannelId(Uuid::parse_str("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee")?);
        let first = derive_pairing_material(key, &challenge_id, &channel_id, "user-a", "thread-a")?;
        let repeated =
            derive_pairing_material(key, &challenge_id, &channel_id, "user-a", "thread-a")?;
        assert_eq!(
            first.code.expose_for_verification(),
            repeated.code.expose_for_verification()
        );
        assert_eq!(first.code_digest, repeated.code_digest);
        assert_eq!(
            first.code_digest,
            "hmac-sha256:9c7e09ba6d1f03ca68ae187ea8b43b1cc1efc0f49d9e898bcbaca1263828e730"
        );
        assert_eq!(
            first.code_digest,
            digest_pairing_candidate(key, &first.code)?
        );
        assert_eq!(first.code.expose_for_verification().len(), 8);
        assert!(first
            .code
            .expose_for_verification()
            .chars()
            .all(|ch| PAIRING_CODE_ALPHABET.contains(ch)));
        assert_ne!(
            first.code_digest,
            derive_pairing_material(key, &challenge_id, &channel_id, "user-b", "thread-a")?
                .code_digest
        );
        assert_eq!(format!("{first:?}"), "PairingMaterial([REDACTED])");
        assert!(!format!("{first:?}").contains(first.code.expose_for_verification()));
        Ok(())
    }
}
