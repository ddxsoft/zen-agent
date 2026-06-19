use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FeishuChannelCheckEvidence, FeishuChannelReadinessState, FeishuChannelReasonCode,
};
use zen_agent_ports::{ChannelStorePort, FeishuOutboundTransportPort};

use crate::channel::api::FeishuTransportCheckRequest;
use crate::channel::snapshot::FeishuTransportCheckSnapshot;

pub async fn run_feishu_transport_check<G, F>(
    store: &G,
    request: FeishuTransportCheckRequest,
    transport: &F,
) -> anyhow::Result<FeishuTransportCheckSnapshot>
where
    G: ChannelStorePort + ?Sized,
    F: FeishuOutboundTransportPort + ?Sized,
{
    let now = OffsetDateTime::now_utc();
    let evidence = match store
        .get_feishu_channel_config_by_adapter_id(&request.adapter_id)
        .await?
    {
        Some(config) if missing_credentials(&config) => FeishuChannelCheckEvidence {
            evidence_id: Uuid::new_v4().to_string(),
            adapter_id: request.adapter_id,
            state: FeishuChannelReadinessState::Blocked,
            reason_code: FeishuChannelReasonCode::CredentialMissing,
            transport: "http".to_owned(),
            endpoint_host_summary: config.base_url_host_summary.clone(),
            credential_ref_summary: vec!["credential refs missing".to_owned()],
            trust_posture: trust_posture(config.trust_policy_ref.as_deref()),
            network_egress_posture: network_posture(config.network_egress_policy_ref.as_deref()),
            redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
            message: Some("credential refs missing".to_owned()),
            checked_at: now,
        },
        Some(config)
            if config
                .network_egress_policy_ref
                .as_deref()
                .is_none_or(str::is_empty) =>
        {
            FeishuChannelCheckEvidence {
                evidence_id: Uuid::new_v4().to_string(),
                adapter_id: request.adapter_id,
                state: FeishuChannelReadinessState::Blocked,
                reason_code: FeishuChannelReasonCode::DeliveryNetworkEgressDenied,
                transport: "http".to_owned(),
                endpoint_host_summary: config.base_url_host_summary.clone(),
                credential_ref_summary: credential_summaries(&config),
                trust_posture: trust_posture(config.trust_policy_ref.as_deref()),
                network_egress_posture: "blocked".to_owned(),
                redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
                message: Some("network blocked".to_owned()),
                checked_at: now,
            }
        }
        Some(config) => {
            let result = transport
                .check_transport(zen_agent_ports::FeishuTransportCheckRequest {
                    adapter_id: request.adapter_id,
                    config,
                    checked_at: now,
                    timeout_ms: 1_000,
                })
                .await?;
            FeishuChannelCheckEvidence {
                evidence_id: Uuid::new_v4().to_string(),
                adapter_id: result.adapter_id,
                state: result.state,
                reason_code: result.reason_code,
                transport: "http".to_owned(),
                endpoint_host_summary: result.endpoint_host_summary,
                credential_ref_summary: result.credential_ref_summary,
                trust_posture: result.trust_posture,
                network_egress_posture: result.network_egress_posture,
                redaction_marker: result.redaction_marker,
                message: result.message,
                checked_at: result.checked_at,
            }
        }
        None => FeishuChannelCheckEvidence {
            evidence_id: Uuid::new_v4().to_string(),
            adapter_id: request.adapter_id,
            state: FeishuChannelReadinessState::Blocked,
            reason_code: FeishuChannelReasonCode::DeliveryConfigMissing,
            transport: "http".to_owned(),
            endpoint_host_summary: "not_configured".to_owned(),
            credential_ref_summary: vec![],
            trust_posture: "unknown".to_owned(),
            network_egress_posture: "unknown".to_owned(),
            redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
            message: Some("config missing".to_owned()),
            checked_at: now,
        },
    };

    let evidence = store.record_feishu_channel_check_evidence(evidence).await?;
    snapshot_from_evidence(evidence)
}

fn snapshot_from_evidence(
    evidence: FeishuChannelCheckEvidence,
) -> anyhow::Result<FeishuTransportCheckSnapshot> {
    Ok(FeishuTransportCheckSnapshot {
        adapter_id: evidence.adapter_id,
        state: evidence.state.as_str().to_owned(),
        reason_code: evidence.reason_code.as_str().to_owned(),
        transport: evidence.transport,
        endpoint_host_summary: evidence.endpoint_host_summary,
        credential_ref_summary: evidence.credential_ref_summary,
        trust_posture: evidence.trust_posture,
        network_egress_posture: evidence.network_egress_posture,
        redaction_marker: evidence.redaction_marker,
        message: evidence.message,
        checked_at: evidence.checked_at.format(&Rfc3339)?,
    })
}

fn missing_credentials(config: &zen_agent_domain::FeishuChannelConfig) -> bool {
    config.app_secret_ref.trim().is_empty() || config.verification_token_ref.trim().is_empty()
}

fn credential_summaries(config: &zen_agent_domain::FeishuChannelConfig) -> Vec<String> {
    let mut refs = vec![
        "app secret ref:present".to_owned(),
        "verification token ref:present".to_owned(),
    ];
    if config
        .encrypt_key_ref
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
    {
        refs.push("encrypt key ref:present".to_owned());
    }
    refs
}

fn trust_posture(value: Option<&str>) -> String {
    if value.is_some_and(|value| !value.trim().is_empty()) {
        "trusted".to_owned()
    } else {
        "unknown".to_owned()
    }
}

fn network_posture(value: Option<&str>) -> String {
    if value.is_some_and(|value| !value.trim().is_empty()) {
        "allowed".to_owned()
    } else {
        "blocked".to_owned()
    }
}
