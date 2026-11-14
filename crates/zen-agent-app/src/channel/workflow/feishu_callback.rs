use serde_json::json;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;
use zen_agent_domain::{
    ChannelId, ChannelIngressDiagnostic, FeishuCallbackEvidence, FeishuCallbackHandlerDisposition,
    FeishuChannelReasonCode,
};
use zen_agent_ports::{
    ChannelStorePort, FeishuCallbackVerificationRequest, FeishuCallbackVerifierPort,
};

use crate::channel::api::{
    ChannelIngressRequest, ChannelIngressResult, FeishuCallbackIngressRequest,
    FeishuCallbackIngressResult,
};

pub enum FeishuCallbackWorkflowStep {
    SubmitApproval(zen_agent_domain::FeishuCallbackNormalizedCardAction, zen_agent_domain::FeishuCallbackReceipt),
    Complete(FeishuCallbackIngressResult),
    SubmitIngress(
        ChannelIngressRequest,
        Option<zen_agent_domain::ExternalIdentity>,
    ),
}

pub async fn prepare_callback_ingress<G, V>(
    store: &G,
    request: FeishuCallbackIngressRequest,
    verifier: &V,
) -> anyhow::Result<FeishuCallbackWorkflowStep>
where
    G: ChannelStorePort + ?Sized,
    V: FeishuCallbackVerifierPort + ?Sized,
{
    let Some(config) = store
        .get_feishu_channel_config_by_adapter_id(&request.adapter_id)
        .await?
    else {
        return Ok(FeishuCallbackWorkflowStep::Complete(terminal_result(
            404,
            FeishuChannelReasonCode::ConfigMissing,
            None,
        )));
    };

    let scoped = config.app_id.is_some();
    let verification = verifier
        .verify_and_normalize(FeishuCallbackVerificationRequest {
            adapter_id: request.adapter_id.clone(),
            config,
            raw_body: request.raw_body,
            headers: request.headers,
            received_at: request.received_at,
        })
        .await?;
    store
        .record_feishu_callback_evidence(verification.evidence.clone())
        .await?;

    match verification.disposition {
        FeishuCallbackHandlerDisposition::AcceptedApproval(event) => {
            let receipt = verification.receipt.ok_or_else(|| anyhow::anyhow!("approval.card.receipt_missing"))?;
            Ok(FeishuCallbackWorkflowStep::SubmitApproval(event, receipt))
        }
        FeishuCallbackHandlerDisposition::Challenge { challenge } => Ok(
            FeishuCallbackWorkflowStep::Complete(challenge_result(challenge)),
        ),
        FeishuCallbackHandlerDisposition::Rejected { reason_code, .. } => Ok(
            FeishuCallbackWorkflowStep::Complete(terminal_result(400, reason_code, None)),
        ),
        FeishuCallbackHandlerDisposition::Skipped {
            reason_code,
            message,
        } => {
            let diagnostic_id = record_callback_diagnostic(
                store,
                &request.adapter_id,
                &verification.evidence,
                message,
            )
            .await?;
            Ok(FeishuCallbackWorkflowStep::Complete(terminal_result(
                200,
                reason_code,
                diagnostic_id,
            )))
        }
        FeishuCallbackHandlerDisposition::Duplicate { .. } => {
            let diagnostic_id = record_callback_diagnostic(
                store,
                &request.adapter_id,
                &verification.evidence,
                "duplicate callback event",
            )
            .await?;
            Ok(FeishuCallbackWorkflowStep::Complete(duplicate_result(
                FeishuChannelReasonCode::EventDuplicate,
                diagnostic_id,
            )))
        }
        FeishuCallbackHandlerDisposition::AcceptedText(event) => {
            let identity = if scoped {
                Some(zen_agent_domain::ExternalIdentity::feishu(
                    &event.app_id,
                    &event.tenant_key,
                    &event.sender_id,
                )?)
            } else {
                None
            };
            let Some(receipt) = verification.receipt else {
                return Ok(FeishuCallbackWorkflowStep::Complete(terminal_result(
                    400,
                    FeishuChannelReasonCode::CallbackInvalid,
                    None,
                )));
            };
            let duplicate_by_event = store
                .get_feishu_callback_receipt_by_event_dedupe_key(
                    &request.adapter_id,
                    &receipt.event_id_dedupe_key,
                )
                .await?
                .is_some();
            let duplicate_by_message = store
                .get_feishu_callback_receipt_by_message_dedupe_key(
                    &request.adapter_id,
                    &receipt.message_id_dedupe_key,
                )
                .await?
                .is_some();
            if duplicate_by_event || duplicate_by_message {
                let diagnostic_id = record_callback_diagnostic(
                    store,
                    &request.adapter_id,
                    &verification.evidence,
                    "duplicate callback event",
                )
                .await?;
                return Ok(FeishuCallbackWorkflowStep::Complete(duplicate_result(
                    FeishuChannelReasonCode::EventDuplicate,
                    diagnostic_id,
                )));
            }

            store.record_feishu_callback_receipt(receipt).await?;
            Ok(FeishuCallbackWorkflowStep::SubmitIngress(
                ChannelIngressRequest {
                    adapter_id: request.adapter_id,
                    external_message_id: event.message_id,
                    external_thread_id: event.chat_id,
                    external_user_id: event.sender_id,
                    text: event.text,
                    attachments_json: "[]".to_owned(),
                    cursor: Some(event.event_id_summary),
                    received_at: Some(event.event_timestamp.format(&Rfc3339)?),
                    skill_names: vec![],
                },
                identity,
            ))
        }
    }
}

pub fn accepted_from_ingress(ingress: ChannelIngressResult) -> FeishuCallbackIngressResult {
    accepted_result(ingress.binding_state, ingress.ingress_diagnostic_id)
}

pub fn challenge_result(challenge: String) -> FeishuCallbackIngressResult {
    FeishuCallbackIngressResult {
        http_status_hint: 200,
        response_json: json!({ "challenge": challenge }).to_string(),
        accepted: false,
        duplicate: false,
        reason_code: None,
        ingress_diagnostic_id: None,
        binding_state: None,
    }
}

pub fn terminal_result(
    http_status_hint: u16,
    reason_code: FeishuChannelReasonCode,
    ingress_diagnostic_id: Option<String>,
) -> FeishuCallbackIngressResult {
    FeishuCallbackIngressResult {
        http_status_hint,
        response_json:
            json!({ "ok": http_status_hint == 200, "reason_code": reason_code.as_str() })
                .to_string(),
        accepted: false,
        duplicate: false,
        reason_code: Some(reason_code.as_str().to_owned()),
        ingress_diagnostic_id,
        binding_state: None,
    }
}

pub fn duplicate_result(
    reason_code: FeishuChannelReasonCode,
    ingress_diagnostic_id: Option<String>,
) -> FeishuCallbackIngressResult {
    FeishuCallbackIngressResult {
        http_status_hint: 200,
        response_json: json!({ "ok": true, "duplicate": true }).to_string(),
        accepted: false,
        duplicate: true,
        reason_code: Some(reason_code.as_str().to_owned()),
        ingress_diagnostic_id,
        binding_state: None,
    }
}

pub fn accepted_result(
    binding_state: String,
    ingress_diagnostic_id: Option<String>,
) -> FeishuCallbackIngressResult {
    FeishuCallbackIngressResult {
        http_status_hint: 200,
        response_json: json!({ "ok": true }).to_string(),
        accepted: true,
        duplicate: false,
        reason_code: Some(FeishuChannelReasonCode::ConfigReady.as_str().to_owned()),
        ingress_diagnostic_id,
        binding_state: Some(binding_state),
    }
}

pub fn diagnostic_from_callback_evidence(
    channel_id: ChannelId,
    evidence: &FeishuCallbackEvidence,
    reason: impl Into<String>,
) -> ChannelIngressDiagnostic {
    let reason = reason.into();
    ChannelIngressDiagnostic::new(
        zen_agent_domain::ChannelIngressDiagnosticId(Uuid::new_v4()),
        channel_id,
        evidence.event_id_summary.clone(),
        "feishu-callback".to_owned(),
        "feishu-callback".to_owned(),
        evidence.event_id_summary.clone(),
        evidence.payload_hash_summary.clone(),
        evidence.observed_at,
        evidence.observed_at,
    )
    .with_attachment_skipped_reason(reason)
}

async fn record_callback_diagnostic<G>(
    store: &G,
    adapter_id: &str,
    evidence: &FeishuCallbackEvidence,
    reason: impl Into<String>,
) -> anyhow::Result<Option<String>>
where
    G: ChannelStorePort + ?Sized,
{
    let Some(channel) = store.get_channel_by_adapter_id(adapter_id).await? else {
        return Ok(None);
    };
    let diagnostic = store
        .record_ingress_diagnostic(diagnostic_from_callback_evidence(
            channel.channel_id,
            evidence,
            reason,
        ))
        .await?;
    Ok(Some(diagnostic.ingress_diagnostic_id.0.to_string()))
}
