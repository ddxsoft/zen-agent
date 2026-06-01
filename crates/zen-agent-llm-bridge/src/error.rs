use taiyi_llm_core::{LlmError, LlmFailureKind};
use zen_agent_domain::NormalizedProviderError;

const MAX_DIAGNOSTIC_CHARS: usize = 220;

pub fn llm_error_to_normalized(error: LlmError) -> NormalizedProviderError {
    match error {
        LlmError::Provider {
            kind,
            status,
            body_excerpt,
            source,
            ..
        } => {
            let timeout_hint = source
                .as_deref()
                .and_then(|source| source.downcast_ref::<reqwest::Error>())
                .is_some_and(reqwest::Error::is_timeout);
            provider_error_to_normalized(
                kind,
                status,
                body_excerpt.or_else(|| source.as_ref().map(ToString::to_string)),
                timeout_hint,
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
        LlmFailureKind::RateLimited { .. } => {
            NormalizedProviderError::rate_limited(status.unwrap_or(429))
        }
        LlmFailureKind::QuotaExceeded => {
            NormalizedProviderError::rate_limited(status.unwrap_or(429))
        }
        LlmFailureKind::ContextOverflow => NormalizedProviderError::prompt_too_long(diagnostic),
        LlmFailureKind::SchemaMismatch => NormalizedProviderError::schema_mismatch(diagnostic),
        LlmFailureKind::InvalidRequest | LlmFailureKind::NonRetryable
            if NormalizedProviderError::is_prompt_too_long_message(&diagnostic) =>
        {
            NormalizedProviderError::prompt_too_long(diagnostic)
        }
        LlmFailureKind::InvalidRequest | LlmFailureKind::NonRetryable
            if looks_like_schema_mismatch(&diagnostic) =>
        {
            NormalizedProviderError::schema_mismatch(diagnostic)
        }
        LlmFailureKind::NonRetryable
            if status.is_some_and(|status| (200..300).contains(&status)) =>
        {
            NormalizedProviderError::schema_mismatch(diagnostic)
        }
        LlmFailureKind::UnsupportedFeature => {
            NormalizedProviderError::unsupported_capability(diagnostic)
        }
        LlmFailureKind::Transient | LlmFailureKind::ProviderOverloaded
            if timeout_hint || looks_like_timeout(&diagnostic) =>
        {
            NormalizedProviderError::timeout(diagnostic)
        }
        LlmFailureKind::Transient | LlmFailureKind::ProviderOverloaded => {
            NormalizedProviderError::http_error(diagnostic)
        }
        LlmFailureKind::InvalidRequest => NormalizedProviderError::schema_mismatch(diagnostic),
        LlmFailureKind::NonRetryable => NormalizedProviderError::unknown(diagnostic),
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
