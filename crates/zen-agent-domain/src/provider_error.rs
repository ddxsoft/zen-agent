use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedProviderError {
    pub category: String,
    pub message: String,
    pub operator_note: String,
}

impl NormalizedProviderError {
    pub fn auth_missing(api_key_env: &str) -> Self {
        Self {
            category: "auth_missing".to_owned(),
            message: format!("missing api key env value for {api_key_env}"),
            operator_note: "Set the configured api_key_env before starting the service.".to_owned(),
        }
    }

    pub fn auth_rejected(status: u16) -> Self {
        Self {
            category: "auth_rejected".to_owned(),
            message: format!("provider rejected credentials with http status {status}"),
            operator_note: "Check the API key/token and provider account permissions.".to_owned(),
        }
    }

    pub fn rate_limited(status: u16) -> Self {
        Self {
            category: "rate_limited".to_owned(),
            message: format!("provider rate limited request with http status {status}"),
            operator_note:
                "Back off, retry later, or switch to a provider/profile with available quota."
                    .to_owned(),
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self {
            category: "timeout".to_owned(),
            message: message.into(),
            operator_note: "Retry or increase timeout_secs if the provider is healthy.".to_owned(),
        }
    }

    pub fn http_error(message: impl Into<String>) -> Self {
        Self {
            category: "http_error".to_owned(),
            message: message.into(),
            operator_note: "Check provider reachability, base_url, and upstream health.".to_owned(),
        }
    }

    pub fn schema_mismatch(message: impl Into<String>) -> Self {
        Self {
            category: "schema_mismatch".to_owned(),
            message: message.into(),
            operator_note: "Check provider compatibility or adapter response decoding.".to_owned(),
        }
    }

    pub fn unsupported_capability(message: impl Into<String>) -> Self {
        Self {
            category: "unsupported_capability".to_owned(),
            message: message.into(),
            operator_note: "Switch to a model/profile that supports the requested capability."
                .to_owned(),
        }
    }

    pub fn prompt_too_long(message: impl Into<String>) -> Self {
        Self {
            category: "prompt_too_long".to_owned(),
            message: message.into(),
            operator_note:
                "Prompt/context exceeded provider limits; use compression checkpoint evidence before retry."
                    .to_owned(),
        }
    }

    pub fn unknown(message: impl Into<String>) -> Self {
        Self {
            category: "unknown_provider_error".to_owned(),
            message: message.into(),
            operator_note:
                "Inspect provider logs and runtime event payload_json for the original error."
                    .to_owned(),
        }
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
