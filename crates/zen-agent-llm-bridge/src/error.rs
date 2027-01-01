use taiyi_llm_core::{LlmError, LlmFailureKind};
use zen_agent_domain::NormalizedProviderError;

const MAX_DIAGNOSTIC_CHARS: usize = 220;

pub fn llm_error_to_normalized(error: LlmError) -> NormalizedProviderError {
    match error {
        LlmError::DeadlineExceeded { timeout_ms } => {
            NormalizedProviderError::timeout(bound_and_redact(&format!(
                "llm request deadline exceeded after {timeout_ms}ms"
            )))
        }
        LlmError::Provider(provider_err) => {
            let taiyi_llm_core::LlmProviderError {
                kind,
                status,
                body_excerpt,
                source,
                retry_after_ms,
                ..
            } = *provider_err;
            // The pinned adapter uses this typed local transport error for its
            // cumulative byte budget. Never infer it from an upstream body.
            let response_limit = matches!(&kind, LlmFailureKind::NonRetryable)
                && source
                    .as_deref()
                    .and_then(|source| source.downcast_ref::<std::io::Error>())
                    .is_some_and(|source| {
                        source.kind() == std::io::ErrorKind::InvalidData
                            && source.to_string() == "response body exceeded configured byte limit"
                    });
            if response_limit {
                return NormalizedProviderError::unknown(
                    "provider response exceeded the configured byte limit",
                );
            }
            let timeout_hint = source
                .as_deref()
                .and_then(|source| source.downcast_ref::<reqwest::Error>())
                .is_some_and(reqwest::Error::is_timeout);
            provider_error_to_normalized(
                kind,
                status,
                body_excerpt.or_else(|| source.as_ref().map(ToString::to_string)),
                timeout_hint,
                retry_after_ms,
            )
        }
        LlmError::Unsupported { message } => {
            NormalizedProviderError::unsupported_capability(bound_and_redact(&message))
        }
        LlmError::Cancelled { message } => NormalizedProviderError::timeout(bound_and_redact(
            &format!("llm request cancelled: {message}"),
        )),
    }
}

fn provider_error_to_normalized(
    kind: LlmFailureKind,
    status: Option<u16>,
    body_excerpt: Option<String>,
    timeout_hint: bool,
    retry_after_ms: Option<u64>,
) -> NormalizedProviderError {
    let diagnostic = body_excerpt.unwrap_or_else(|| format!("llm provider failure: {kind:?}"));
    let diagnostic = bound_and_redact(&diagnostic);

    match kind {
        LlmFailureKind::AuthMissing => {
            NormalizedProviderError::auth_missing("configured credential")
        }
        LlmFailureKind::AuthRejected => {
            NormalizedProviderError::auth_rejected(status.unwrap_or(401))
        }
        LlmFailureKind::RateLimited {
            retry_after_ms: kind_retry_after_ms,
        } => NormalizedProviderError::http_status(
            status.unwrap_or(429),
            retry_after_ms.or(kind_retry_after_ms),
        ),
        LlmFailureKind::QuotaExceeded => {
            NormalizedProviderError::rate_limited(status.unwrap_or(429))
        }
        LlmFailureKind::ContextOverflow => NormalizedProviderError::prompt_too_long(
            "provider rejected request because prompt/context is too long",
        ),
        LlmFailureKind::SchemaMismatch => NormalizedProviderError::schema_mismatch(
            "provider response did not match the expected schema",
        ),
        LlmFailureKind::InvalidRequest | LlmFailureKind::NonRetryable
            if NormalizedProviderError::is_prompt_too_long_message(&diagnostic) =>
        {
            NormalizedProviderError::prompt_too_long(
                "provider rejected request because prompt/context is too long",
            )
        }
        LlmFailureKind::InvalidRequest | LlmFailureKind::NonRetryable
            if looks_like_schema_mismatch(&diagnostic) =>
        {
            NormalizedProviderError::schema_mismatch(
                "provider response did not match the expected schema",
            )
        }
        LlmFailureKind::NonRetryable
            if status.is_some_and(|status| (200..300).contains(&status)) =>
        {
            NormalizedProviderError::schema_mismatch(
                "provider response did not match the expected schema",
            )
        }
        LlmFailureKind::UnsupportedFeature => NormalizedProviderError::unsupported_capability(
            "configured provider does not support the requested capability",
        ),
        LlmFailureKind::Transient | LlmFailureKind::ProviderOverloaded
            if timeout_hint || looks_like_timeout(&diagnostic) =>
        {
            NormalizedProviderError::timeout("provider request timed out")
        }
        LlmFailureKind::Transient | LlmFailureKind::ProviderOverloaded => status
            .map(|status| NormalizedProviderError::http_status(status, retry_after_ms))
            .unwrap_or_else(|| NormalizedProviderError::http_error("provider transport failure")),
        LlmFailureKind::InvalidRequest => NormalizedProviderError::schema_mismatch(format!(
            "provider rejected an invalid request: {diagnostic}"
        )),
        LlmFailureKind::NonRetryable => {
            NormalizedProviderError::unknown("provider returned an unclassified failure")
        }
    }
}

fn looks_like_timeout(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("timeout") || lower.contains("timed out")
}

fn looks_like_schema_mismatch(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("schema")
        || lower.contains("tool response")
        || lower.contains("invalid json")
        || lower.contains("decode")
        || lower.contains("deserialize")
}

fn bound_and_redact(value: &str) -> String {
    let redacted = redact_secret_like_tokens(value);
    let mut bounded = redacted
        .chars()
        .take(MAX_DIAGNOSTIC_CHARS)
        .collect::<String>();
    if redacted.chars().count() > MAX_DIAGNOSTIC_CHARS {
        bounded.push_str("...");
    }
    bounded
}

fn redact_secret_like_tokens(value: &str) -> String {
    value
        .split_whitespace()
        .map(|token| {
            let lower = token.to_ascii_lowercase();
            if lower.starts_with("sk-")
                || lower.contains("api_key")
                || lower.contains("apikey")
                || lower.contains("secret")
            {
                "[REDACTED]"
            } else {
                token
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
