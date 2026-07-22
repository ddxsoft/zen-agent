use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedProviderError {
    pub category: String,
    pub message: String,
    #[serde(default)]
    pub status_code: Option<u16>,
    #[serde(default)]
    pub retry_after_ms: Option<u64>,
    pub operator_note: String,
}

impl NormalizedProviderError {
    fn new(
        category: impl Into<String>,
        message: impl Into<String>,
        operator_note: impl Into<String>,
        status_code: Option<u16>,
        retry_after_ms: Option<u64>,
    ) -> Self {
        Self {
            category: category.into(),
            message: message.into(),
            operator_note: operator_note.into(),
            status_code,
            retry_after_ms,
        }
    }

    pub fn auth_missing(api_key_env: &str) -> Self {
        Self::new(
            "auth_missing",
            format!("missing api key env value for {api_key_env}"),
            "Set the configured api_key_env before starting the service.",
            None,
            None,
        )
    }

    pub fn auth_rejected(status: u16) -> Self {
        Self::new(
            "auth_rejected",
            format!("provider rejected credentials with http status {status}"),
            "Check the API key/token and provider account permissions.",
            Some(status),
            None,
        )
    }

    pub fn rate_limited(status: u16) -> Self {
        Self::new(
            "rate_limited",
            format!("provider rate limited request with http status {status}"),
            "Back off, retry later, or switch to a provider/profile with available quota.",
            Some(status),
            None,
        )
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(
            "timeout",
            message,
            "Retry or increase timeout_secs if the provider is healthy.",
            None,
            None,
        )
    }

    pub fn http_error(message: impl Into<String>) -> Self {
        Self::new(
            "http_error",
            message,
            "Check provider reachability, base_url, and upstream health.",
            None,
            None,
        )
    }

    pub fn schema_mismatch(message: impl Into<String>) -> Self {
        Self::new(
            "schema_mismatch",
            message,
            "Check provider compatibility or adapter response decoding.",
            None,
            None,
        )
    }

    pub fn unsupported_capability(message: impl Into<String>) -> Self {
        Self::new(
            "unsupported_capability",
            message,
            "Switch to a model/profile that supports the requested capability.",
            None,
            None,
        )
    }

    pub fn prompt_too_long(message: impl Into<String>) -> Self {
        Self::new("prompt_too_long", message,
            "Prompt/context exceeded provider limits; use compression checkpoint evidence before retry.", None, None)
    }

    pub fn unknown(message: impl Into<String>) -> Self {
        Self::new(
            "unknown_provider_error",
            message,
            "Inspect provider logs and runtime event payload_json for the original error.",
            None,
            None,
        )
    }

    pub fn transport(category: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(category, message,
            "Retry only when the bounded model reliability policy classifies this transport failure as transient.",
            None, None)
    }

    pub fn http_status(status: u16, retry_after_ms: Option<u64>) -> Self {
        let category = match status {
            408 | 500 | 502 | 503 | 504 => format!("http_{status}"),
            429 => "rate_limited".to_owned(),
            401 | 403 => "auth_rejected".to_owned(),
            _ => "http_error".to_owned(),
        };
        Self::new(
            category,
            format!("provider returned http status {status}"),
            "Inspect provider reachability and account status without exposing the response body.",
            Some(status),
            retry_after_ms,
        )
    }

    pub fn overload(message: impl Into<String>, retry_after_ms: Option<u64>) -> Self {
        Self::new(
            "overloaded",
            message,
            "Provider reported temporary overload.",
            None,
            retry_after_ms,
        )
    }

    pub fn billing(message: impl Into<String>) -> Self {
        Self::new(
            "billing",
            message,
            "Check provider billing and quota before retrying.",
            None,
            None,
        )
    }

    pub fn is_prompt_too_long_message(message: &str) -> bool {
        let lower = message.to_ascii_lowercase();
        lower.contains("maximum context length")
            || lower.contains("context_length_exceeded")
            || lower.contains("context length")
            || lower.contains("prompt is too long")
            || lower.contains("too many tokens")
            || lower.contains("tokens exceeded")
    }
}

impl std::fmt::Display for NormalizedProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NormalizedProviderError {}
