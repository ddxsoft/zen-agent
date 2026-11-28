use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{
    FeishuCallbackVerifier, FeishuHttpFailure, FeishuHttpResponse, FeishuOutboundTransport,
    ScriptedFeishuHttpClient, StaticFeishuCallbackSecretResolver,
    StaticFeishuOutboundSecretResolver,
};
use zen_agent_domain::{
    FeishuCallbackEventMode, FeishuCallbackHandlerDisposition, FeishuChannelConfig,
    FeishuChannelConfigId, FeishuChannelReadinessState, FeishuChannelReasonCode,
};
use zen_agent_ports::{
    ChannelStreamAbandonRequest, ChannelStreamDeliveryPort, ChannelStreamDraftRequest,
    ChannelStreamFinalizeRequest, ChannelStreamUpdateRequest, FeishuCallbackHeaders,
    FeishuCallbackVerificationRequest, FeishuCallbackVerifierPort, FeishuOutboundTransportPort,
    FeishuSendTextRequest, FeishuTransportCheckRequest, CHANNEL_STREAM_DELIVERY_REDACTION_MARKER,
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
            r#"{"schema":"2.0","header":{"event_id":"evt_fixture_text","event_type":"im.message.receive_v1","app_id":"cli_fixture_app","tenant_key":"tenant_fixture"},"event":{"sender":{"sender_id":{"open_id":"ou_fixture_sender"}},"message":{"message_id":"om_fixture_message","chat_id":"oc_fixture_chat","chat_type":"group","message_type":"text","create_time":"1770000000123","content":"{\"text\":\"hello from feishu\"}"}}}"#,
        )?;
    let body = format!(r#"{{"encrypt":"{encrypted}"}}"#);
    let headers = signed_headers(body.as_bytes());
    let mut req = request(true, body.as_bytes(), headers);
    req.config.app_id = Some("cli_fixture_app".to_owned());
    req.config.tenant_key = Some("tenant_fixture".to_owned());

    let result = verifier(true).verify_and_normalize(req).await?;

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
async fn inbound_feishu_encrypted_callback_fails_closed_on_missing_scope_signature_or_stale_clock(
) -> anyhow::Result<()> {
    let encrypted =
        FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::encrypt_payload_for_test(
            ENCRYPT_KEY,
            r#"{"schema":"2.0","header":{"event_id":"evt_fixture_text","event_type":"im.message.receive_v1","app_id":"cli_fixture_app","tenant_key":"tenant_fixture"},"event":{"sender":{"sender_id":{"open_id":"ou_fixture_sender"}},"message":{"message_id":"om_fixture_message","chat_id":"oc_fixture_chat","chat_type":"group","message_type":"text","create_time":"1770000000123","content":"{\"text\":\"hello\"}"}}}"#,
        )?;
    let body = format!(r#"{{"encrypt":"{encrypted}"}}"#);

    // 1. Missing app_id/tenant_key in config must fail closed when encrypt_key is enabled.
    let missing_scope = verifier(true)
        .verify_and_normalize(request(
            true,
            body.as_bytes(),
            signed_headers(body.as_bytes()),
        ))
        .await?;
    assert!(matches!(
        missing_scope.disposition,
        FeishuCallbackHandlerDisposition::Rejected {
            reason_code: FeishuChannelReasonCode::CallbackInvalid,
            ..
        }
    ));

    // 2. Missing signature headers must fail closed before decryption.
    let mut missing_sig_req = request(true, body.as_bytes(), FeishuCallbackHeaders::default());
    missing_sig_req.config.app_id = Some("cli_fixture_app".to_owned());
    missing_sig_req.config.tenant_key = Some("tenant_fixture".to_owned());
    let missing_sig = verifier(true).verify_and_normalize(missing_sig_req).await?;
    assert!(matches!(
        missing_sig.disposition,
        FeishuCallbackHandlerDisposition::Rejected {
            reason_code: FeishuChannelReasonCode::CallbackSignatureRejected,
            ..
        }
    ));

    // 3. Expired header timestamp (>300s skew) must fail closed even with valid signature.
    let stale_ts = "1769999000";
    let stale_headers = FeishuCallbackHeaders {
        timestamp: Some(stale_ts.to_owned()),
        nonce: Some("nonce-stale".to_owned()),
        signature: Some(
            FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::signature_for_test(
                stale_ts,
                "nonce-stale",
                ENCRYPT_KEY,
                body.as_bytes(),
            ),
        ),
    };
    let mut stale_req = request(true, body.as_bytes(), stale_headers);
    stale_req.config.app_id = Some("cli_fixture_app".to_owned());
    stale_req.config.tenant_key = Some("tenant_fixture".to_owned());
    let stale_res = verifier(true).verify_and_normalize(stale_req).await?;
    assert!(matches!(
        stale_res.disposition,
        FeishuCallbackHandlerDisposition::Rejected {
            reason_code: FeishuChannelReasonCode::CallbackInvalid,
            ..
        }
    ));

    // 4. Encrypted url_verification without signature headers must be rejected.
    let challenge_enc =
        FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::encrypt_payload_for_test(
            ENCRYPT_KEY,
            r#"{"type":"url_verification","token":"fixture-token","challenge":"challenge-enc"}"#,
        )?;
    let challenge_body = format!(r#"{{"encrypt":"{challenge_enc}"}}"#);
    let challenge_unsigned = verifier(true)
        .verify_and_normalize(request(
            true,
            challenge_body.as_bytes(),
            FeishuCallbackHeaders::default(),
        ))
        .await?;
    assert!(matches!(
        challenge_unsigned.disposition,
        FeishuCallbackHandlerDisposition::Rejected {
            reason_code: FeishuChannelReasonCode::CallbackSignatureRejected,
            ..
        }
    ));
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
        app_id: None,
        tenant_key: None,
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

#[tokio::test]
async fn outbound_feishu_text_builds_send_message_request() -> anyhow::Result<()> {
    let adapter = outbound_adapter().with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success","data":{"message_id":"om_fixture_sent"}}"#,
            )),
    );

    adapter.send_text(send_request()).await?;
    let calls = adapter.http_calls();

    assert_eq!(calls[1].method, "POST");
    assert_eq!(
        calls[1].path,
        "/open-apis/im/v1/messages?receive_id_type=chat_id"
    );
    assert_eq!(
        calls[1].authorization.as_deref(),
        Some("Bearer t-fixture-token")
    );
    assert_eq!(calls[1].json_body["receive_id"], "oc_fixture_chat");
    assert_eq!(calls[1].json_body["msg_type"], "text");
    assert_eq!(
        calls[1].json_body["content"],
        serde_json::json!("{\"text\":\"hello from zen\"}")
    );
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_resolves_tenant_token_inside_adapter_boundary() -> anyhow::Result<()> {
    let adapter = outbound_adapter().with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success","data":{"message_id":"om_fixture_sent"}}"#,
            )),
    );

    adapter.send_text(send_request()).await?;
    let calls = adapter.http_calls();

    assert_eq!(
        calls[0].path,
        "/open-apis/auth/v3/tenant_access_token/internal"
    );
    assert_eq!(calls[0].json_body["app_id"], "cli_a***prod");
    assert_eq!(calls[0].json_body["app_secret"], "fixture-app-secret");
    assert!(calls[0].authorization.is_none());
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_success_returns_message_id_summary_and_payload_hash() -> anyhow::Result<()>
{
    let adapter = outbound_adapter().with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success","data":{"message_id":"om_fixture_sent"}}"#,
            )),
    );

    let result = adapter.send_text(send_request()).await?;

    assert_eq!(result.reason_code, FeishuChannelReasonCode::DeliveryReady);
    assert_eq!(
        result.provider_message_id_summary.as_deref(),
        Some("om:***sent")
    );
    assert!(result.adapter_payload_hash.starts_with("sha256:"));
    assert!(!result.retryable);
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_auth_rejected_is_redacted() -> anyhow::Result<()> {
    let adapter = outbound_adapter().with_http(ScriptedFeishuHttpClient::new().push_response(
        FeishuHttpResponse::json(
            401,
            r#"{"code":99991663,"msg":"bad app_secret fixture-app-secret"}"#,
        ),
    ));

    let result = adapter.send_text(send_request()).await?;

    assert_eq!(
        result.reason_code,
        FeishuChannelReasonCode::DeliveryAuthRejected
    );
    assert!(!serde_json::to_string(&result)?.contains("fixture-app-secret"));
    assert!(!result.retryable);
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_permission_missing_is_redacted() -> anyhow::Result<()> {
    let adapter = outbound_adapter().with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                403,
                r#"{"code":99991403,"msg":"permission denied for im:message"}"#,
            )),
    );

    let result = adapter.send_text(send_request()).await?;

    assert_eq!(
        result.reason_code,
        FeishuChannelReasonCode::DeliveryPermissionMissing
    );
    assert!(!result.retryable);
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_rate_limited_is_retryable() -> anyhow::Result<()> {
    let result = outbound_adapter()
        .with_http(
            ScriptedFeishuHttpClient::new()
                .push_response(FeishuHttpResponse::json(200, r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#))
                .push_response(FeishuHttpResponse::json(429, r#"{"code":99991429,"msg":"too many requests"}"#)),
        )
        .send_text(send_request())
        .await?;

    assert_eq!(
        result.reason_code,
        FeishuChannelReasonCode::DeliveryRateLimited
    );
    assert!(result.retryable);
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_timeout_is_retryable() -> anyhow::Result<()> {
    let result = outbound_adapter()
        .with_http(ScriptedFeishuHttpClient::new().push_failure(FeishuHttpFailure::Timeout))
        .send_text(send_request())
        .await?;

    assert_eq!(result.reason_code, FeishuChannelReasonCode::DeliveryTimeout);
    assert!(result.retryable);
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_schema_mismatch_is_degraded() -> anyhow::Result<()> {
    let result = outbound_adapter()
        .with_http(
            ScriptedFeishuHttpClient::new()
                .push_response(FeishuHttpResponse::json(200, r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#))
                .push_response(FeishuHttpResponse::json(200, r#"{"code":0,"msg":"success","data":{}}"#)),
        )
        .send_text(send_request())
        .await?;

    assert_eq!(
        result.reason_code,
        FeishuChannelReasonCode::DeliverySchemaMismatch
    );
    assert!(!result.retryable);
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_does_not_return_raw_token_or_secret() -> anyhow::Result<()> {
    let adapter = outbound_adapter().with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success","data":{"message_id":"om_fixture_sent"}}"#,
            )),
    );

    let check = adapter.check_transport(check_request()).await?;
    let sent = adapter.send_text(send_request()).await?;
    let serialized = format!(
        "{}{}",
        serde_json::to_string(&check)?,
        serde_json::to_string(&sent)?
    );

    assert!(!serialized.contains("t-fixture-token"));
    assert!(!serialized.contains("fixture-app-secret"));
    assert!(!serialized.contains("tenant_access_token"));
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_text_draft_lifecycle_uses_feishu_message_boundary() -> anyhow::Result<()> {
    let stream_config = stream_config(
        "feishu.production",
        "cli_a***stream",
        "credential://channel/feishu/app-secret-stream",
    );
    let adapter = outbound_adapter_with_secret(
        &stream_config.app_secret_ref,
        "fixture-app-secret-stream",
    )
    .with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success","data":{"message_id":"om_fixture_draft"}}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success"}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success"}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success"}"#,
            )),
    );

    let draft = adapter
        .send_draft(ChannelStreamDraftRequest {
            adapter_id: "feishu.production".to_owned(),
            config: stream_config.clone(),
            thread_binding_id: "thread-binding-1".to_owned(),
            external_thread_id: "oc_fixture_chat".to_owned(),
            receive_id_type: "chat_id".to_owned(),
            text: "draft text".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;
    adapter
        .update_draft(ChannelStreamUpdateRequest {
            config: stream_config.clone(),
            handle: draft.handle.clone(),
            text: "updated text".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;
    adapter
        .finalize_draft(ChannelStreamFinalizeRequest {
            config: stream_config.clone(),
            handle: draft.handle.clone(),
            text: "final text".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;
    adapter
        .abandon_draft(ChannelStreamAbandonRequest {
            config: stream_config.clone(),
            handle: draft.handle,
            timeout_ms: 1_000,
        })
        .await?;

    let calls = adapter.http_calls();
    let token_calls: Vec<_> = calls
        .iter()
        .filter(|call| call.path == "/open-apis/auth/v3/tenant_access_token/internal")
        .collect();
    assert_eq!(token_calls.len(), 4);
    for call in &token_calls {
        assert_eq!(call.json_body["app_id"], stream_config.app_id_summary);
        assert_eq!(call.json_body["app_secret"], "fixture-app-secret-stream");
    }

    let message_calls: Vec<_> = calls
        .iter()
        .filter(|call| call.path != "/open-apis/auth/v3/tenant_access_token/internal")
        .collect();

    assert_eq!(message_calls.len(), 4);
    assert_eq!(message_calls[0].method, "POST");
    assert_eq!(
        message_calls[0].path,
        "/open-apis/im/v1/messages?receive_id_type=chat_id"
    );
    assert_eq!(message_calls[0].json_body["receive_id"], "oc_fixture_chat");
    assert_eq!(message_calls[0].json_body["msg_type"], "text");
    assert_eq!(
        message_calls[0].json_body["content"],
        serde_json::json!("{\"text\":\"draft text\"}")
    );
    assert_eq!(message_calls[1].method, "PATCH");
    assert_eq!(
        message_calls[1].path,
        "/open-apis/im/v1/messages/om_fixture_draft"
    );
    assert_eq!(
        message_calls[1].json_body["content"],
        serde_json::json!("{\"text\":\"updated text\"}")
    );
    assert_eq!(message_calls[2].method, "PATCH");
    assert_eq!(
        message_calls[2].path,
        "/open-apis/im/v1/messages/om_fixture_draft"
    );
    assert_eq!(
        message_calls[2].json_body["content"],
        serde_json::json!("{\"text\":\"final text\"}")
    );
    assert_eq!(message_calls[3].method, "DELETE");
    assert_eq!(
        message_calls[3].path,
        "/open-apis/im/v1/messages/om_fixture_draft"
    );
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_text_draft_result_is_redaction_safe() -> anyhow::Result<()> {
    let adapter = outbound_adapter_with_secret(
        "credential://channel/feishu/app-secret-stream",
        "fixture-app-secret-stream",
    )
    .with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success","data":{"message_id":"om_fixture_draft"}}"#,
            )),
    );

    let draft = adapter
        .send_draft(ChannelStreamDraftRequest {
            adapter_id: "feishu.production".to_owned(),
            config: stream_config(
                "feishu.production",
                "cli_a***stream",
                "credential://channel/feishu/app-secret-stream",
            ),
            thread_binding_id: "thread-binding-1".to_owned(),
            external_thread_id: "oc_fixture_chat".to_owned(),
            receive_id_type: "chat_id".to_owned(),
            text: "draft text".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;
    let serialized = serde_json::to_string(&draft)?;

    assert!(serialized.contains(CHANNEL_STREAM_DELIVERY_REDACTION_MARKER));
    assert!(!serialized.contains("t-fixture-token"));
    assert!(!serialized.contains("fixture-app-secret-stream"));
    assert!(!serialized.contains("tenant_access_token"));
    assert!(!serialized.contains("om_fixture_draft"));
    assert_eq!(
        draft.provider_message_id_summary.as_deref(),
        Some("om:***raft")
    );
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_text_draft_error_path_does_not_leak_raw_response() -> anyhow::Result<()> {
    let adapter = outbound_adapter_with_secret(
        "credential://channel/feishu/app-secret-stream",
        "fixture-app-secret-stream",
    )
    .with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                500,
                r#"{"code":500123,"msg":"provider failed bearer t-fixture-token fixture-app-secret-stream raw-response-body"}"#,
            )),
    );

    let error = adapter
        .send_draft(ChannelStreamDraftRequest {
            adapter_id: "feishu.production".to_owned(),
            config: stream_config(
                "feishu.production",
                "cli_a***stream",
                "credential://channel/feishu/app-secret-stream",
            ),
            thread_binding_id: "thread-binding-1".to_owned(),
            external_thread_id: "oc_fixture_chat".to_owned(),
            receive_id_type: "chat_id".to_owned(),
            text: "draft text".to_owned(),
            timeout_ms: 1_000,
        })
        .await
        .expect_err("draft send should fail on provider error");
    let serialized = format!("{error:?}");

    assert!(serialized.contains("channel.stream.feishu"));
    assert!(!serialized.contains("raw-response-body"));
    assert!(!serialized.contains("t-fixture-token"));
    assert!(!serialized.contains("fixture-app-secret-stream"));
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_text_draft_finalize_rejection_uses_finalize_reason_labels(
) -> anyhow::Result<()> {
    let stream_config = stream_config(
        "feishu.production",
        "cli_a***stream",
        "credential://channel/feishu/app-secret-stream",
    );
    let adapter = outbound_adapter_with_secret(
        &stream_config.app_secret_ref,
        "fixture-app-secret-stream",
    )
    .with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success","data":{"message_id":"om_fixture_draft"}}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                500,
                r#"{"code":500123,"msg":"provider failed raw-response-body"}"#,
            )),
    );

    let draft = adapter
        .send_draft(ChannelStreamDraftRequest {
            adapter_id: "feishu.production".to_owned(),
            config: stream_config.clone(),
            thread_binding_id: "thread-binding-1".to_owned(),
            external_thread_id: "oc_fixture_chat".to_owned(),
            receive_id_type: "chat_id".to_owned(),
            text: "draft text".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;

    let error = adapter
        .finalize_draft(ChannelStreamFinalizeRequest {
            config: stream_config,
            handle: draft.handle,
            text: "final text".to_owned(),
            timeout_ms: 1_000,
        })
        .await
        .expect_err("finalize should fail on provider error");
    let rendered = format!("{error:?}");

    assert!(rendered.contains("channel.stream.feishu.finalize_rejected"));
    assert!(!rendered.contains("update_rejected"));
    assert!(!rendered.contains("raw-response-body"));
    Ok(())
}

#[tokio::test]
async fn outbound_feishu_text_draft_finalize_http_failure_uses_finalize_http_failed(
) -> anyhow::Result<()> {
    let stream_config = stream_config(
        "feishu.production",
        "cli_a***stream",
        "credential://channel/feishu/app-secret-stream",
    );
    let adapter = outbound_adapter_with_secret(
        &stream_config.app_secret_ref,
        "fixture-app-secret-stream",
    )
    .with_http(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"success","data":{"message_id":"om_fixture_draft"}}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"msg":"ok","tenant_access_token":"t-fixture-token","expire":7200}"#,
            ))
            .push_failure(FeishuHttpFailure::Network),
    );

    let draft = adapter
        .send_draft(ChannelStreamDraftRequest {
            adapter_id: "feishu.production".to_owned(),
            config: stream_config.clone(),
            thread_binding_id: "thread-binding-1".to_owned(),
            external_thread_id: "oc_fixture_chat".to_owned(),
            receive_id_type: "chat_id".to_owned(),
            text: "draft text".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;

    let error = adapter
        .finalize_draft(ChannelStreamFinalizeRequest {
            config: stream_config,
            handle: draft.handle,
            text: "final text".to_owned(),
            timeout_ms: 1_000,
        })
        .await
        .expect_err("finalize should fail on http failure");
    let rendered = format!("{error:?}");

    assert!(rendered.contains("channel.stream.feishu.finalize_http_failed"));
    assert!(!rendered.contains("update_http_failed"));
    Ok(())
}

fn outbound_adapter(
) -> FeishuOutboundTransport<StaticFeishuOutboundSecretResolver, ScriptedFeishuHttpClient> {
    outbound_adapter_with_secret(
        "credential://channel/feishu/app-secret",
        "fixture-app-secret",
    )
}

fn outbound_adapter_with_secret(
    secret_ref: &str,
    secret: &str,
) -> FeishuOutboundTransport<StaticFeishuOutboundSecretResolver, ScriptedFeishuHttpClient> {
    FeishuOutboundTransport::new(
        StaticFeishuOutboundSecretResolver::new().with_app_secret(secret_ref, secret),
        ScriptedFeishuHttpClient::new(),
    )
}

fn check_request() -> FeishuTransportCheckRequest {
    FeishuTransportCheckRequest {
        adapter_id: "feishu.production".to_owned(),
        config: config(false, OffsetDateTime::now_utc()),
        checked_at: OffsetDateTime::now_utc(),
        timeout_ms: 1_000,
    }
}

fn send_request() -> FeishuSendTextRequest {
    FeishuSendTextRequest {
        adapter_id: "feishu.production".to_owned(),
        config: config(false, OffsetDateTime::now_utc()),
        receive_id_type: "chat_id".to_owned(),
        receive_id: "oc_fixture_chat".to_owned(),
        text: "hello from zen".to_owned(),
        timeout_ms: 1_000,
    }
}

fn stream_config(
    adapter_id: &str,
    app_id_summary: &str,
    app_secret_ref: &str,
) -> FeishuChannelConfig {
    let mut config = config(false, OffsetDateTime::now_utc());
    config.adapter_id = adapter_id.to_owned();
    config.app_id_summary = app_id_summary.to_owned();
    config.app_secret_ref = app_secret_ref.to_owned();
    config
}
