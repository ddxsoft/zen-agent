use std::sync::{Arc, Mutex};

use taiyi_llm_core::LlmFailureKind;
use taiyi_llm_reliable::{LlmFallbackEvent, LlmFallbackEventKind, LlmFallbackEventSink, LlmRoute};
use zen_agent_llm_bridge::events::{fallback_event_to_payload, ZenAgentFallbackEventSink};

#[test]
fn projects_route_failed_event_to_provider_error_payload_shape() {
    let event = LlmFallbackEvent::new(
        LlmFallbackEventKind::RouteFailed,
        Some("req_1".to_owned()),
        &LlmRoute::new("route_1", "openai", "gpt-test"),
        Some(LlmFailureKind::RateLimited {
            retry_after_ms: Some(1000),
        }),
        Some(2),
        true,
    )
    .with_provider_metadata(
        Some(429),
        Some(1000),
        Some("rate_limit_exceeded: sk-live-secret"),
    );
    let event = event.with_stream_phase("before_first_visible_event");

    let payload = fallback_event_to_payload(event);

    assert_eq!(payload["kind"], "provider_error_classified");
    assert_eq!(payload["request_id"], "req_1");
    assert_eq!(payload["route_id"], "route_1");
    assert_eq!(payload["provider_id"], "openai");
    assert_eq!(payload["model"], "gpt-test");
    assert_eq!(payload["attempt"], 2);
    assert_eq!(payload["failure_kind"], "rate_limited");
    assert_eq!(payload["credential_rotated"], true);
    assert_eq!(payload["status"], 429);
    assert_eq!(payload["retry_after_ms"], 1000);
    assert_eq!(payload["diagnostic_code"], "rate_limit_exceeded");
    assert_eq!(payload["stream_phase"], "before_first_visible_event");
    assert!(!payload.to_string().contains("sk-live-secret"));
}

#[test]
fn projects_fallback_selected_event_to_provider_fallback_payload_shape_without_secrets() {
    let event = LlmFallbackEvent::new(
        LlmFallbackEventKind::FallbackSelected,
        Some("req_2".to_owned()),
        &LlmRoute::new("route_2", "anthropic", "claude-test"),
        None,
        None,
        false,
    );

    let payload = fallback_event_to_payload(event);

    assert_eq!(payload["kind"], "provider_fallback_selected");
    assert_eq!(payload["request_id"], "req_2");
    assert_eq!(payload["route_id"], "route_2");
    assert_eq!(payload["provider_id"], "anthropic");
    assert_eq!(payload["model"], "claude-test");
    assert_eq!(payload["attempt"], serde_json::Value::Null);
    assert_eq!(payload["failure_kind"], serde_json::Value::Null);
    assert_eq!(payload["credential_rotated"], false);
    assert!(!payload.to_string().contains("sk-"));
    assert!(payload["status"].is_null());
    assert!(payload["retry_after_ms"].is_null());
    assert!(payload["diagnostic_code"].is_null());
}

#[tokio::test]
async fn sink_records_projected_payloads_via_callback() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = ZenAgentFallbackEventSink::new({
        let seen = seen.clone();
        move |payload| {
            seen.lock().expect("payload mutex poisoned").push(payload);
        }
    });

    sink.record(LlmFallbackEvent::route_failed(
        "req_3",
        LlmRoute::new("route_3", "static", "static-test"),
        LlmFailureKind::AuthMissing,
    ))
    .await
    .expect("sink should record");

    let seen = seen.lock().expect("payload mutex poisoned");
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0]["failure_kind"], "auth_missing");
}
