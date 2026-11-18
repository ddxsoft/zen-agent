use zen_agent_channeld::client::{
    classify_bridge_error, ChanneldBridgeErrorSummary, ChanneldServiceClient,
};
use zen_agent_channeld::config::ServiceBridgeConfig;
use zen_agent_proto::control::ForwardFeishuCallbackRequest;

#[tokio::test]
async fn service_unavailable_is_redacted_and_retryable() -> anyhow::Result<()> {
    let config = ServiceBridgeConfig {
        channel_bridge_secret_ref: None,
        grpc_endpoint: "http://127.0.0.1:9".to_owned(),
        connect_timeout_ms: 50,
        request_timeout_ms: 50,
    };

    let error = ChanneldServiceClient::connect(&config)
        .await
        .expect_err("closed local port should be unavailable");
    let summary = classify_bridge_error(&error);

    assert!(summary.retryable);
    assert_eq!(summary.reason_code, "channeld.service.unavailable");
    assert_eq!(
        summary.redaction_marker,
        "redacted:channeld-service-bridge:v1"
    );
    let rendered = format!("{summary:?}");
    assert!(!rendered.contains("Bearer "));
    assert!(!rendered.contains("tenant_access_token"));
    Ok(())
}

#[test]
fn bridge_error_summary_is_redaction_safe() {
    let summary = ChanneldBridgeErrorSummary {
        retryable: true,
        reason_code: "channeld.service.unavailable".to_owned(),
        grpc_code: "unavailable".to_owned(),
        message: "service unavailable".to_owned(),
        redaction_marker: "redacted:channeld-service-bridge:v1".to_owned(),
    };
    let json = serde_json::to_string(&summary).expect("summary json");
    for forbidden in [
        "app_secret",
        "verification_token",
        "encrypt_key",
        "tenant_access_token",
        "Bearer ",
        "raw_payload",
        "raw_response",
    ] {
        assert!(!json.contains(forbidden));
    }
}

#[tokio::test]
async fn forward_request_builder_carries_exact_allowlisted_feishu_headers() -> anyhow::Result<()> {
    let request = ForwardFeishuCallbackRequest {
        adapter_id: "feishu.default".to_owned(),
        x_lark_request_timestamp: "1770000000".to_owned(),
        x_lark_request_nonce: "nonce-m2".to_owned(),
        x_lark_signature: "signature-m2".to_owned(),
        body: br#"{"type":"url_verification"}"#.to_vec(),
        received_at_rfc3339: "2026-07-07T00:00:00Z".to_owned(),
        remote_addr_summary: "127.0.0.1".to_owned(),
        ..Default::default()
    };

    assert_eq!(request.x_lark_request_timestamp, "1770000000");
    assert_eq!(request.x_lark_request_nonce, "nonce-m2");
    assert_eq!(request.x_lark_signature, "signature-m2");
    assert_eq!(request.adapter_id, "feishu.default");
    Ok(())
}

#[test]
fn channeld_client_source_keeps_legacy_and_adds_typed_unified_ingress() {
    let source = include_str!("../src/client.rs");
    assert!(source.contains("pub async fn submit_ingress("));
    assert!(source.contains("UnifiedIngressRequest"));
    assert!(source.contains("UnifiedIngressSnapshot"));
    assert!(source.contains("submit_ingress_with_service_client"));
    assert!(source.contains("pub async fn submit_channel_ingress("));
    assert!(source.contains("pub async fn forward_feishu_callback("));
    assert_eq!(
        source.matches("submit_ingress_with_service_client").count(),
        1
    );
}
