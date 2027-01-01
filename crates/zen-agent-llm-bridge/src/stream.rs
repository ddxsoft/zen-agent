use taiyi_llm_core::{LlmError, LlmFailureKind, LlmFinishReason, LlmStreamEvent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZenAgentStreamProjection {
    MessageStarted,
    AssistantTextDelta {
        delta: String,
    },
    ThinkingDelta {
        delta: String,
    },
    ToolCallStarted {
        id: String,
        name: String,
    },
    ToolCallArgumentsDelta {
        id: String,
        delta: String,
    },
    ToolCallEnded {
        id: String,
    },
    Usage {
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    },
    MessageEnded {
        finish_reason: Option<String>,
    },
    ProviderError {
        failure_kind: String,
        status: Option<u16>,
        retry_after_ms: Option<u64>,
        diagnostic: Option<String>,
    },
}

pub fn project_stream_event(event: LlmStreamEvent) -> Option<ZenAgentStreamProjection> {
    match event {
        LlmStreamEvent::MessageStart => Some(ZenAgentStreamProjection::MessageStarted),
        LlmStreamEvent::TextDelta(delta) => {
            Some(ZenAgentStreamProjection::AssistantTextDelta { delta })
        }
        LlmStreamEvent::ThinkingDelta(delta) => {
            Some(ZenAgentStreamProjection::ThinkingDelta { delta })
        }
        LlmStreamEvent::ToolCallStart { id, name } => {
            Some(ZenAgentStreamProjection::ToolCallStarted { id, name })
        }
        LlmStreamEvent::ToolCallArgumentsDelta { id, delta } => {
            Some(ZenAgentStreamProjection::ToolCallArgumentsDelta { id, delta })
        }
        LlmStreamEvent::ToolCallEnd { id } => Some(ZenAgentStreamProjection::ToolCallEnded { id }),
        LlmStreamEvent::Usage(usage) => Some(ZenAgentStreamProjection::Usage {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            total_tokens: usage.total_tokens,
        }),
        LlmStreamEvent::MessageEnd { finish_reason } => {
            Some(ZenAgentStreamProjection::MessageEnded {
                finish_reason: finish_reason.map(finish_reason_label),
            })
        }
    }
}

pub fn project_stream_error(error: LlmError) -> ZenAgentStreamProjection {
    match error {
        LlmError::Provider(provider_err) => {
            let taiyi_llm_core::LlmProviderError {
                kind,
                status,
                body_excerpt,
                retry_after_ms,
                ..
            } = *provider_err;
            ZenAgentStreamProjection::ProviderError {
                failure_kind: failure_kind_label(&kind).to_owned(),
                status,
                retry_after_ms,
                diagnostic: body_excerpt,
            }
        }
        other => ZenAgentStreamProjection::ProviderError {
            failure_kind: "non_provider".to_owned(),
            status: None,
            retry_after_ms: None,
            diagnostic: Some(other.to_string()),
        },
    }
}

fn finish_reason_label(reason: LlmFinishReason) -> String {
    match reason {
        LlmFinishReason::Stop => "stop",
        LlmFinishReason::Length => "length",
        LlmFinishReason::ToolCalls => "tool_calls",
        LlmFinishReason::ContentFilter => "content_filter",
        LlmFinishReason::Other(_) => "other",
    }
    .to_owned()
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
