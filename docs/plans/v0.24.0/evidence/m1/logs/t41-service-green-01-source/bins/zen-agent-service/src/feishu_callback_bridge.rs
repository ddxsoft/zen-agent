use anyhow::Result;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_app::{FeishuCallbackIngressRequest, ZenAgentApp};
use zen_agent_ports::{FeishuCallbackHeaders, FeishuCallbackVerifierPort};
use zen_agent_proto::control::{ForwardFeishuCallbackReply, ForwardFeishuCallbackRequest};

pub const MAX_FORWARD_FEISHU_CALLBACK_BODY_BYTES: usize = 256 * 1024;
pub const CHANNELD_FEISHU_CALLBACK_REDACTION_MARKER: &str = "redacted:channeld-feishu-callback:v1";

pub async fn forward_feishu_callback_with_verifier<V>(
    app: &ZenAgentApp,
    request: ForwardFeishuCallbackRequest,
    verifier: &V,
) -> Result<ForwardFeishuCallbackReply>
where
    V: FeishuCallbackVerifierPort,
{
    if request.body.len() > MAX_FORWARD_FEISHU_CALLBACK_BODY_BYTES {
        return Ok(reply(
            413,
            r#"{"ok":false,"reason_code":"channel.feishu.body.too_large"}"#,
            "channel.feishu.body.too_large",
            "",
            hash_summary(&request.body),
        ));
    }

    // The forwarding client cannot choose the verification clock.
    let received_at = OffsetDateTime::now_utc();
    let body_hash = hash_summary(&request.body);

    let result = app
        .channel()
        .submit_feishu_callback_ingress(
            FeishuCallbackIngressRequest {
                adapter_id: request.adapter_id,
                raw_body: request.body,
                headers: FeishuCallbackHeaders {
                    timestamp: non_empty(request.x_lark_request_timestamp),
                    nonce: non_empty(request.x_lark_request_nonce),
                    signature: non_empty(request.x_lark_signature),
                },
                received_at,
            },
            verifier,
        )
        .await?;

    let reason_code = if result.http_status_hint == 200 {
        "channel.feishu.callback.accepted"
    } else {
        "channel.feishu.callback.invalid"
    };

    Ok(reply(
        result.http_status_hint as i32,
        &result.response_json,
        reason_code,
        "",
        body_hash,
    ))
}

fn reply(
    http_status: i32,
    response_body: &str,
    reason_code: &str,
    receipt_id: &str,
    adapter_payload_hash: String,
) -> ForwardFeishuCallbackReply {
    ForwardFeishuCallbackReply {
        http_status,
        response_body: response_body.as_bytes().to_vec(),
        reason_code: reason_code.to_owned(),
        receipt_id: receipt_id.to_owned(),
        adapter_payload_hash,
        redaction_marker: CHANNELD_FEISHU_CALLBACK_REDACTION_MARKER.to_owned(),
    }
}

fn non_empty(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}

fn hash_summary(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    format!("sha256:{out}")
}

/// Independent bridge credential, never a user bearer token. Do not log values.
pub fn authorize_channel_bridge(
    metadata: &tonic::metadata::MetadataMap,
    expected: &str,
) -> std::result::Result<(), tonic::Status> {
    if metadata.get_all("x-zen-channel-bridge").iter().count() != 1 {
        return Err(tonic::Status::unauthenticated(
            "channel bridge credential rejected",
        ));
    }
    let provided = metadata
        .get("x-zen-channel-bridge")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let left = Sha256::digest(provided.as_bytes());
    let right = Sha256::digest(expected.as_bytes());
    let difference = left
        .iter()
        .zip(right.iter())
        .fold(0u8, |diff, (a, b)| diff | (a ^ b));
    if expected.len() < 32
        || !expected.bytes().all(|byte| byte.is_ascii_graphic())
        || provided.is_empty()
        || difference != 0
    {
        return Err(tonic::Status::unauthenticated(
            "channel bridge credential rejected",
        ));
    }
    Ok(())
}
