use std::fmt;

const REDACTED: &str = "[REDACTED]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    Unreachable {
        endpoint: String,
    },
    InvalidEndpoint {
        endpoint: String,
        reason: String,
    },
    Timeout {
        endpoint: String,
    },
    RpcFailed {
        code: String,
        message: String,
    },
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", format_client_error(self))
    }
}

impl std::error::Error for ClientError {}

pub fn validate_endpoint(endpoint: &str) -> Result<(), ClientError> {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        return Err(ClientError::InvalidEndpoint {
            endpoint: endpoint.to_owned(),
            reason: "endpoint must not be empty".to_owned(),
        });
    }
    trimmed.parse::<http::Uri>().map_err(|err| ClientError::InvalidEndpoint {
        endpoint: endpoint.to_owned(),
        reason: err.to_string(),
    })?;
    Ok(())
}

pub fn format_client_error(err: &ClientError) -> String {
    match err {
        ClientError::Unreachable { endpoint } => {
            format!("zen-agent-service not reachable at {endpoint}; is it running?")
        }
        ClientError::InvalidEndpoint { endpoint, reason } => {
            format!("invalid endpoint: {endpoint} ({reason})")
        }
        ClientError::Timeout { endpoint } => {
            format!("timed out connecting to {endpoint}")
        }
        ClientError::RpcFailed { code, message } => {
            format!("RPC failed ({code}): {}", redact_sensitive(message))
        }
    }
}

/// Strips sensitive values from free-form text (Bearer tokens, key=value secrets).
pub fn redact_sensitive(text: &str) -> String {
    let mut result = text.to_owned();
    result = redact_after_prefix(&result, "Bearer ");
    for key in ["tenant_access_token=", "app_secret="] {
        result = redact_after_prefix(&result, key);
    }
    result
}

/// Replaces the sensitive value immediately following `prefix` with `[REDACTED]`.
/// The value runs until the next whitespace or end of string. Other text is preserved.
fn redact_after_prefix(text: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(idx) = rest.find(prefix) {
        out.push_str(&rest[..idx + prefix.len()]);
        rest = &rest[idx + prefix.len()..];
        let token_end = rest
            .char_indices()
            .find(|(_, c)| c.is_whitespace())
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        out.push_str(REDACTED);
        rest = &rest[token_end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_sensitive_preserves_plain_text() {
        assert_eq!(redact_sensitive("connection refused"), "connection refused");
    }

    #[test]
    fn redact_sensitive_handles_multiple_patterns() {
        let input = "Bearer tok1 and tenant_access_token=sec2 trailing";
        let out = redact_sensitive(input);
        assert!(!out.contains("tok1"));
        assert!(!out.contains("sec2"));
        assert!(out.contains("Bearer [REDACTED]"));
        assert!(out.contains("tenant_access_token=[REDACTED]"));
        assert!(out.contains("trailing"));
    }
}
