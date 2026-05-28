use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{FeishuCallbackVerifier, StaticFeishuCallbackSecretResolver};
use zen_agent_domain::{
    FeishuCallbackEventMode, FeishuCallbackHandlerDisposition, FeishuChannelConfig,
    FeishuChannelConfigId, FeishuChannelReadinessState, FeishuChannelReasonCode,
};
use zen_agent_ports::{
    FeishuCallbackHeaders, FeishuCallbackVerificationRequest, FeishuCallbackVerifierPort,
};

const VERIFICATION_TOKEN: &str = "fixture-token";
const ENCRYPT_KEY: &str = "abcdefghijklmnopqrstuvwxyz123456";

#[tokio::test]
async fn inbound_feishu_callback_challenge_plaintext_returns_challenge_response(
) -> anyhow::Result<()> {
    let result = verifier(false)
        .verify_and_normalize(request(
            false,
            br#"{"type":"url_verification","token":"fixture-token","challenge":"challenge-fixture"}"#,
            FeishuCallbackHeaders::default(),
        ))
        .await?;

    assert_eq!(
        result.disposition,
        FeishuCallbackHandlerDisposition::Challenge {
            challenge: "challenge-fixture".to_owned()
        }
    );
    assert!(result.receipt.is_none());
    assert!(result.evidence.validate().is_ok());
    Ok(())
}

#[tokio::test]
async fn inbound_feishu_callback_invalid_token_is_rejected_redacted() -> anyhow::Result<()> {
    let result = verifier(false)
        .verify_and_normalize(request(
            false,
            br#"{"type":"url_verification","token":"wrong-token","challenge":"challenge-fixture"}"#,
            FeishuCallbackHeaders::default(),
        ))
        .await?;

    assert!(matches!(
        result.disposition,
        FeishuCallbackHandlerDisposition::Rejected {
            reason_code: FeishuChannelReasonCode::CallbackInvalid,
            ..
        }
    ));
    assert!(!result
        .evidence
        .message
        .unwrap_or_default()
        .contains("wrong-token"));
    Ok(())
}

#[tokio::test]
async fn inbound_feishu_callback_invalid_signature_is_rejected_redacted() -> anyhow::Result<()> {
    let result = verifier(true)
        .verify_and_normalize(request(
            true,
            br#"{"encrypt":"invalid"}"#,
            FeishuCallbackHeaders {
                timestamp: Some("1770000000".to_owned()),
                nonce: Some("nonce-fixture".to_owned()),
                signature: Some("bad-signature".to_owned()),
            },
        ))
        .await?;

    assert!(matches!(
        result.disposition,
        FeishuCallbackHandlerDisposition::Rejected {
            reason_code: FeishuChannelReasonCode::CallbackSignatureRejected,
            ..
        }
    ));
    assert!(result.evidence.validate().is_ok());
    Ok(())
}

#[tokio::test]
async fn inbound_feishu_callback_encrypted_payload_decrypts_then_normalizes_text_event(
) -> anyhow::Result<()> {
    let encrypted =
        FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::encrypt_payload_for_test(
            ENCRYPT_KEY,
            r#"{"schema":"2.0","header":{"event_id":"evt_fixture_text","event_type":"im.message.receive_v1","tenant_key":"tenant_fixture"},"event":{"sender":{"sender_id":{"open_id":"ou_fixture_sender"}},"message":{"message_id":"om_fixture_message","chat_id":"oc_fixture_chat","message_type":"text","create_time":"1770000000123","content":"{\"text\":\"hello from feishu\"}"}}}"#,
        )?;
    let body = format!(r#"{{"encrypt":"{encrypted}"}}"#);
    let headers = signed_headers(body.as_bytes());

    let result = verifier(true)
        .verify_and_normalize(request(true, body.as_bytes(), headers))
        .await?;

    let FeishuCallbackHandlerDisposition::AcceptedText(event) = result.disposition else {
        panic!("expected accepted text event");
    };
    assert_eq!(event.message_id, "om_fixture_message");
    assert_eq!(event.chat_id, "oc_fixture_chat");
    assert_eq!(event.sender_id, "ou_fixture_sender");
    assert_eq!(event.text, "hello from feishu");
    assert!(event.payload_hash_summary.starts_with("sha256:"));
    assert!(result.receipt.unwrap().validate().is_ok());
    Ok(())
}

#[tokio::test]
async fn inbound_feishu_callback_decrypt_failure_is_rejected_redacted() -> anyhow::Result<()> {
    let body = br#"{"encrypt":"not-base64"}"#;
    let result = verifier(true)
        .verify_and_normalize(request(true, body, signed_headers(body)))
        .await?;

    assert!(matches!(
        result.disposition,
        FeishuCallbackHandlerDisposition::Rejected {
            reason_code: FeishuChannelReasonCode::CallbackDecryptFailed,
            ..
        }
    ));
    assert!(!result
        .evidence
        .message
        .unwrap_or_default()
        .contains("not-base64"));
    Ok(())
}

#[tokio::test]
async fn inbound_feishu_callback_non_text_message_is_skipped_redacted() -> anyhow::Result<()> {
    let body = br#"{"schema":"2.0","header":{"event_id":"evt_fixture_image","event_type":"im.message.receive_v1","tenant_key":"tenant_fixture","token":"fixture-token"},"event":{"sender":{"sender_id":{"open_id":"ou_fixture_sender"}},"message":{"message_id":"om_fixture_image","chat_id":"oc_fixture_chat","message_type":"image","create_time":"1770000000123","content":"{}"}}}"#;
    let result = verifier(false)
        .verify_and_normalize(request(false, body, FeishuCallbackHeaders::default()))
        .await?;

    assert!(matches!(
        result.disposition,
        FeishuCallbackHandlerDisposition::Skipped { .. }
    ));
    assert!(result.evidence.validate().is_ok());
    Ok(())
}

#[tokio::test]
async fn inbound_feishu_callback_payload_hash_is_stable_and_no_raw_payload_is_returned(
) -> anyhow::Result<()> {
    let body = br#"{"schema":"2.0","header":{"event_id":"evt_fixture_text","event_type":"im.message.receive_v1","tenant_key":"tenant_fixture","token":"fixture-token"},"event":{"sender":{"sender_id":{"open_id":"ou_fixture_sender"}},"message":{"message_id":"om_fixture_message","chat_id":"oc_fixture_chat","message_type":"text","create_time":"1770000000123","content":"{\"text\":\"stable hash\"}"}}}"#;

    let first = verifier(false)
        .verify_and_normalize(request(false, body, FeishuCallbackHeaders::default()))
        .await?;
    let second = verifier(false)
        .verify_and_normalize(request(false, body, FeishuCallbackHeaders::default()))
        .await?;

    assert_eq!(
        first.evidence.payload_hash_summary,
        second.evidence.payload_hash_summary
    );
    let serialized = serde_json::to_string(&first)?;
    assert!(!serialized.contains("stable hash\\\""));
    assert!(!serialized.contains("fixture-token"));
    Ok(())
}

fn verifier(encrypted: bool) -> FeishuCallbackVerifier<StaticFeishuCallbackSecretResolver> {
    let resolver = StaticFeishuCallbackSecretResolver::new()
        .with_secret(
            "credential://channel/feishu/verification-token",
            VERIFICATION_TOKEN,
        )
        .with_secret("credential://channel/feishu/encrypt-key", ENCRYPT_KEY);
    let _ = encrypted;
    FeishuCallbackVerifier::new(resolver)
}

fn request(
    encrypted: bool,
    raw_body: &[u8],
    headers: FeishuCallbackHeaders,
) -> FeishuCallbackVerificationRequest {
    let now = OffsetDateTime::from_unix_timestamp(1_770_000_000).unwrap();
    FeishuCallbackVerificationRequest {
        adapter_id: "feishu.production".to_owned(),
        config: config(encrypted, now),
        raw_body: raw_body.to_vec(),
        headers,
        received_at: now,
    }
}

fn config(encrypted: bool, now: OffsetDateTime) -> FeishuChannelConfig {
    FeishuChannelConfig {
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: "feishu.production".to_owned(),
        tenant_key_summary: "tenant:***prod".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential://channel/feishu/app-secret".to_owned(),
        verification_token_ref: "credential://channel/feishu/verification-token".to_owned(),
        encrypt_key_ref: encrypted.then(|| "credential://channel/feishu/encrypt-key".to_owned()),
        encrypted_callback_enabled: encrypted,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: false,
        network_egress_policy_ref: None,
        trust_policy_ref: None,
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}

fn signed_headers(raw_body: &[u8]) -> FeishuCallbackHeaders {
    FeishuCallbackHeaders {
        timestamp: Some("1770000000".to_owned()),
        nonce: Some("nonce-fixture".to_owned()),
        signature: Some(
            FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::signature_for_test(
                "1770000000",
                "nonce-fixture",
                ENCRYPT_KEY,
                raw_body,
            ),
        ),
    }
}
