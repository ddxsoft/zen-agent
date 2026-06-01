use taiyi_llm_core::{LlmError, LlmFailureKind};
use zen_agent_llm_bridge::error::llm_error_to_normalized;

#[test]
fn maps_provider_failure_kinds_to_zen_agent_categories() {
    let cases = [
        (
            LlmFailureKind::AuthMissing,
            Some(401),
            Some("missing credential env ref OPENAI_API_KEY"),
            "auth_missing",
        ),
        (
            LlmFailureKind::AuthRejected,
            Some(403),
            Some("invalid api key"),
            "auth_rejected",
        ),
        (
            LlmFailureKind::RateLimited {
                retry_after_ms: Some(1000),
            },
            Some(429),
            Some("quota exceeded"),
            "rate_limited",
        ),
        (
            LlmFailureKind::QuotaExceeded,
            Some(429),
            Some("quota exceeded"),
            "rate_limited",
        ),
        (
            LlmFailureKind::ContextOverflow,
            Some(400),
            Some("maximum context length exceeded"),
            "prompt_too_long",
        ),
        (
            LlmFailureKind::SchemaMismatch,
            Some(422),
            Some("tool response does not match schema"),
            "schema_mismatch",
        ),
        (
            LlmFailureKind::InvalidRequest,
            Some(400),
            Some("invalid tool response"),
            "schema_mismatch",
        ),
    ];

    for (kind, status, body, expected_category) in cases {
        let normalized = llm_error_to_normalized(LlmError::provider(
            kind,
            Some("openai".to_owned()),
            Some("gpt-test".to_owned()),
            status,
            body.map(str::to_owned),
            None,
        ));
        assert_eq!(normalized.category, expected_category);
    }
}

#[test]
fn maps_timeout_and_unsupported_errors() {
    let timeout = llm_error_to_normalized(LlmError::provider(
        LlmFailureKind::Transient,
        Some("openai".to_owned()),
        Some("gpt-test".to_owned()),
        None,
        Some("request timed out after 30s".to_owned()),
        None,
    ));
    assert_eq!(timeout.category, "timeout");

    let unsupported = llm_error_to_normalized(LlmError::unsupported("vision is not supported"));
    assert_eq!(unsupported.category, "unsupported_capability");
}

#[test]
fn bounds_and_redacts_diagnostics() {
    let normalized = llm_error_to_normalized(LlmError::provider(
        LlmFailureKind::NonRetryable,
        Some("openai".to_owned()),
        Some("gpt-test".to_owned()),
        Some(500),
        Some(format!(
            "provider returned secret sk-live-abc123 and token {}",
            "x".repeat(400)
        )),
        None,
    ));

    assert_eq!(normalized.category, "unknown_provider_error");
    assert!(normalized.message.len() <= 240);
    assert!(!normalized.message.contains("sk-live-abc123"));
    assert!(normalized.message.contains("[REDACTED]"));
}
