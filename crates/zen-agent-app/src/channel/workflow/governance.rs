use time::{Duration, OffsetDateTime};

use crate::app::contracts::{
    ChannelDeliverySourceAuthorization, ChannelDeliverySourceAuthorizationPort,
};
use zen_agent_domain::{
    evaluate_channel_delivery_governance, Channel, ChannelCapability,
    ChannelDeliveryGovernanceDecision, ChannelDeliveryGovernanceDisposition,
    ChannelDeliveryGovernanceInput, ChannelDeliveryGovernanceReason, ChannelDeliveryLimitEvidence,
    ChannelDeliveryPurpose, ChannelKind, ChannelPairingChallengeId, ChannelThreadBinding,
    ChannelThreadBindingState, DeliveryAttempt, DeliveryAttemptId, EgressEvent,
    FeishuChannelReadinessState,
};
use zen_agent_ports::{
    ChannelDeliveryAdmissionRequest, ChannelDeliveryGovernanceStatePort, ChannelPairingStorePort,
    ChannelStorePort,
};

pub(crate) struct ChannelDeliveryGovernanceRequest<'a> {
    pub channel: &'a Channel,
    pub thread: &'a ChannelThreadBinding,
    pub egress: &'a EgressEvent,
    pub delivery_attempt_id: DeliveryAttemptId,
    pub body_bytes: u64,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChannelDeliveryGovernanceOutcome {
    pub decision: ChannelDeliveryGovernanceDecision,
    pub disposition: ChannelDeliveryGovernanceDisposition,
    pub reason_code: Option<String>,
    pub next_eligible_at: Option<OffsetDateTime>,
}

pub(crate) async fn evaluate_and_admit_channel_delivery(
    channels: &dyn ChannelStorePort,
    pairings: &dyn ChannelPairingStorePort,
    governance: &dyn ChannelDeliveryGovernanceStatePort,
    source_authorization: &dyn ChannelDeliverySourceAuthorizationPort,
    request: ChannelDeliveryGovernanceRequest<'_>,
) -> ChannelDeliveryGovernanceOutcome {
    let policy = match governance
        .get_channel_delivery_governance_policy(&request.channel.channel_id)
        .await
    {
        Ok(policy) => policy.unwrap_or_default(),
        Err(_) => return dependency_unavailable(request.now),
    };
    if !policy.enforcement_enabled {
        return outcome_from_decision(ChannelDeliveryGovernanceDecision::Allow, request.now);
    }

    let pairing_context_valid = match pairing_context_valid(pairings, &request).await {
        Ok(valid) => valid,
        Err(_) => return dependency_unavailable(request.now),
    };
    let (outbound_enabled, credential_ready, network_egress_allowed) =
        match transport_evidence(channels, request.channel, policy.enforcement_enabled).await {
            Ok(evidence) => evidence,
            Err(_) => return dependency_unavailable(request.now),
        };
    let source = request.egress.source_evidence.as_ref();
    let workspace_id = source
        .map(|evidence| evidence.workspace_id.as_str())
        .unwrap_or(request.thread.workspace_id.as_str());
    let source_authorization = if matches!(
        request.egress.delivery_purpose,
        ChannelDeliveryPurpose::Scheduled | ChannelDeliveryPurpose::Delegated
    ) {
        let Some(evidence) = source else {
            return outcome_from_decision(
                ChannelDeliveryGovernanceDecision::Reject {
                    reason: ChannelDeliveryGovernanceReason::SchedulerDenied,
                },
                request.now,
            );
        };
        match source_authorization
            .inspect_channel_delivery_source(evidence, request.now)
            .await
        {
            Ok(authorization) => authorization,
            Err(_) => return dependency_unavailable(request.now),
        }
    } else {
        ChannelDeliverySourceAuthorization {
            scheduler_allowed: true,
            autonomy_allowed: true,
            delegation_allowed: true,
        }
    };
    let scheduler_allowed = source_authorization.scheduler_allowed;
    let autonomy_allowed = source_authorization.autonomy_allowed;
    let delegation_allowed = source_authorization.delegation_allowed;

    let pairing_purpose = matches!(
        request.egress.delivery_purpose,
        ChannelDeliveryPurpose::PairingChallenge | ChannelDeliveryPurpose::PairingResult
    );
    let mut input = ChannelDeliveryGovernanceInput {
        channel_exists: true,
        channel_enabled: request.channel.state == zen_agent_domain::ChannelState::Enabled,
        outbound_capability: request
            .channel
            .capabilities
            .contains(&ChannelCapability::OutboundText),
        binding_state: if pairing_purpose && pairing_context_valid {
            ChannelThreadBindingState::ReviewNeeded
        } else {
            request.thread.state.clone()
        },
        delivery_purpose: request.egress.delivery_purpose,
        pairing_context_valid,
        outbound_enabled,
        credential_ready,
        network_egress_allowed,
        rate: ChannelDeliveryLimitEvidence::allowed(),
        quota: ChannelDeliveryLimitEvidence::allowed(),
        scheduler_allowed,
        autonomy_allowed,
        delegation_allowed,
    };

    if policy.enforcement_enabled && permits_admission(&input) {
        let admission = governance
            .admit_or_expand_channel_delivery(ChannelDeliveryAdmissionRequest {
                delivery_attempt_id: request.delivery_attempt_id,
                workspace_id: workspace_id.to_owned(),
                channel_id: request.channel.channel_id.clone(),
                body_bytes: request.body_bytes,
                now: request.now,
                policy,
            })
            .await;
        match admission {
            Ok(admission) => {
                input.rate = admission.rate;
                input.quota = admission.quota;
            }
            Err(_) => return dependency_unavailable(request.now),
        }
    }

    outcome_from_decision(evaluate_channel_delivery_governance(&input), request.now)
}

pub(crate) fn apply_governance_outcome(
    mut attempt: DeliveryAttempt,
    outcome: &ChannelDeliveryGovernanceOutcome,
    now: OffsetDateTime,
) -> DeliveryAttempt {
    match outcome.disposition {
        ChannelDeliveryGovernanceDisposition::Allow => {
            attempt.governance_decision = Some("ALLOW".to_owned());
            attempt.governance_reason_code = None;
            attempt.next_eligible_at = None;
            attempt
        }
        ChannelDeliveryGovernanceDisposition::Paused
        | ChannelDeliveryGovernanceDisposition::Retry => attempt.governance_deferred(
            outcome.disposition,
            decision_reason(&outcome.decision)
                .unwrap_or(ChannelDeliveryGovernanceReason::DependencyUnavailable),
            outcome
                .next_eligible_at
                .unwrap_or(now + Duration::seconds(60)),
            now,
        ),
        ChannelDeliveryGovernanceDisposition::DeadLetter => attempt.governance_rejected(
            decision_reason(&outcome.decision)
                .unwrap_or(ChannelDeliveryGovernanceReason::DependencyUnavailable),
            now,
        ),
    }
}

fn permits_admission(input: &ChannelDeliveryGovernanceInput) -> bool {
    input.channel_exists
        && input.channel_enabled
        && input.outbound_capability
        && if matches!(
            input.delivery_purpose,
            ChannelDeliveryPurpose::PairingChallenge | ChannelDeliveryPurpose::PairingResult
        ) {
            input.binding_state == ChannelThreadBindingState::ReviewNeeded
                && input.pairing_context_valid
        } else {
            input.binding_state == ChannelThreadBindingState::Active
        }
        && input.outbound_enabled
        && input.credential_ready
        && input.network_egress_allowed
        && (!matches!(
            input.delivery_purpose,
            ChannelDeliveryPurpose::Scheduled | ChannelDeliveryPurpose::Delegated
        ) || (input.scheduler_allowed && input.autonomy_allowed))
        && (input.delivery_purpose != ChannelDeliveryPurpose::Delegated || input.delegation_allowed)
}

async fn pairing_context_valid(
    pairings: &dyn ChannelPairingStorePort,
    request: &ChannelDeliveryGovernanceRequest<'_>,
) -> anyhow::Result<bool> {
    if !matches!(
        request.egress.delivery_purpose,
        ChannelDeliveryPurpose::PairingChallenge | ChannelDeliveryPurpose::PairingResult
    ) {
        return Ok(true);
    }
    if !request.channel.pairing_policy.enabled {
        return Ok(false);
    }
    let Some(reference) = request.egress.delivery_reference_id.as_deref() else {
        return Ok(false);
    };
    let challenge_id = ChannelPairingChallengeId(uuid::Uuid::parse_str(reference)?);
    Ok(pairings
        .list_pairing_challenges(Some(&request.channel.channel_id), 100)
        .await?
        .into_iter()
        .any(|challenge| {
            challenge.pairing_challenge_id == challenge_id
                && challenge.channel_id == request.channel.channel_id
                && challenge.thread_binding_id.as_ref() == Some(&request.thread.thread_binding_id)
        }))
}

async fn transport_evidence(
    channels: &dyn ChannelStorePort,
    channel: &Channel,
    enforcement_enabled: bool,
) -> anyhow::Result<(bool, bool, bool)> {
    if !enforcement_enabled || channel.kind != ChannelKind::Feishu {
        return Ok((true, true, true));
    }
    let config = channels
        .get_feishu_channel_config_by_adapter_id(&channel.adapter_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("feishu governance config missing"))?;
    let check = channels
        .get_latest_feishu_channel_check_evidence(&channel.adapter_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("feishu governance check missing"))?;
    Ok((
        config.outbound_text_enabled,
        config.has_required_credential_refs()
            && config.readiness_state == FeishuChannelReadinessState::Ready
            && check.state == FeishuChannelReadinessState::Ready,
        check.network_egress_posture == "allowed",
    ))
}

fn dependency_unavailable(now: OffsetDateTime) -> ChannelDeliveryGovernanceOutcome {
    outcome_from_decision(
        ChannelDeliveryGovernanceDecision::Defer {
            reason: ChannelDeliveryGovernanceReason::DependencyUnavailable,
            next_eligible_at: None,
        },
        now,
    )
}

fn outcome_from_decision(
    decision: ChannelDeliveryGovernanceDecision,
    now: OffsetDateTime,
) -> ChannelDeliveryGovernanceOutcome {
    let (disposition, reason_code, next_eligible_at) = match &decision {
        ChannelDeliveryGovernanceDecision::Allow => {
            (ChannelDeliveryGovernanceDisposition::Allow, None, None)
        }
        ChannelDeliveryGovernanceDecision::Defer {
            reason,
            next_eligible_at,
        } => (
            if next_eligible_at.is_some() {
                ChannelDeliveryGovernanceDisposition::Retry
            } else {
                ChannelDeliveryGovernanceDisposition::Paused
            },
            Some(reason.as_str().to_owned()),
            Some(next_eligible_at.unwrap_or(now + Duration::seconds(60))),
        ),
        ChannelDeliveryGovernanceDecision::Reject { reason } => (
            ChannelDeliveryGovernanceDisposition::DeadLetter,
            Some(reason.as_str().to_owned()),
            None,
        ),
    };
    ChannelDeliveryGovernanceOutcome {
        decision,
        disposition,
        reason_code,
        next_eligible_at,
    }
}

fn decision_reason(
    decision: &ChannelDeliveryGovernanceDecision,
) -> Option<ChannelDeliveryGovernanceReason> {
    match decision {
        ChannelDeliveryGovernanceDecision::Allow => None,
        ChannelDeliveryGovernanceDecision::Defer { reason, .. }
        | ChannelDeliveryGovernanceDecision::Reject { reason } => Some(*reason),
    }
}
