use std::sync::Arc;

use taiyi_llm_core::{LlmError, LlmFailureKind};
use taiyi_llm_reliable::{LlmFallbackEvent, LlmFallbackEventKind, LlmFallbackEventSink};

pub fn fallback_event_to_payload(event: LlmFallbackEvent) -> serde_json::Value {
    serde_json::json!({
        "kind": match event.kind {
            LlmFallbackEventKind::RouteFailed => "provider_error_classified",
            LlmFallbackEventKind::FallbackSelected => "reactive_retry_attempt_recorded",
        },
        "request_id": event.request_id,
        "route_id": event.route_id,
        "provider_id": event.provider_id,
        "model": event.model,
        "attempt": event.attempt,
        "failure_kind": event.failure_kind.as_ref().map(failure_kind_label),
        "credential_rotated": event.credential_rotated,
        "status": event.status,
        "retry_after_ms": event.retry_after_ms,
        "diagnostic_code": event.diagnostic_code,
        "stream_phase": event.stream_phase,
    })
}

pub struct ZenAgentFallbackEventSink {
    callback: Arc<dyn Fn(serde_json::Value) + Send + Sync>,
}

impl ZenAgentFallbackEventSink {
    pub fn new(callback: impl Fn(serde_json::Value) + Send + Sync + 'static) -> Self {
        Self {
            callback: Arc::new(callback),
        }
    }
}

#[async_trait::async_trait]
impl LlmFallbackEventSink for ZenAgentFallbackEventSink {
    async fn record(&self, event: LlmFallbackEvent) -> Result<(), LlmError> {
        (self.callback)(fallback_event_to_payload(event));
        Ok(())
    }
}

fn failure_kind_label(kind: &LlmFailureKind) -> &'static str {
    match kind {
        LlmFailureKind::AuthMissing => "auth_missing",
        LlmFailureKind::AuthRejected => "auth_rejected",
        LlmFailureKind::RateLimited { .. } => "rate_limited",
        LlmFailureKind::QuotaExceeded => "quota_exceeded",
        LlmFailureKind::ContextOverflow => "context_overflow",
        LlmFailureKind::Transient => "transient",
        LlmFailureKind::ProviderOverloaded => "provider_overloaded",
        LlmFailureKind::SchemaMismatch => "schema_mismatch",
        LlmFailureKind::InvalidRequest => "invalid_request",
        LlmFailureKind::UnsupportedFeature => "unsupported_feature",
        LlmFailureKind::NonRetryable => "non_retryable",
    }
}


