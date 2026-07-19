use std::fmt;

const REDACTED: &str = "[REDACTED]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    Unreachable { endpoint: String },
    InvalidEndpoint { endpoint: String, reason: String },
    Timeout { endpoint: String },
    RpcFailed { code: String, message: String },
    InvalidResponse { message: String },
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
    trimmed
        .parse::<http::Uri>()
        .map_err(|err| ClientError::InvalidEndpoint {
            endpoint: endpoint.to_owned(),
            reason: err.to_string(),
        })?;
    Ok(())
}

pub fn format_client_error(err: &ClientError) -> String {
    match err {
        ClientError::Unreachable { endpoint } => {
            format!(
                "zen-agent-service not reachable at {}; is it running?",
                redact_sensitive(endpoint)
            )
        }
        ClientError::InvalidEndpoint { endpoint, reason } => {
            format!(
                "invalid endpoint: {} ({})",
                redact_sensitive(endpoint),
                redact_sensitive(reason)
            )
        }
        ClientError::Timeout { endpoint } => {
            format!("timed out connecting to {}", redact_sensitive(endpoint))
        }
        ClientError::RpcFailed { code, message } => {
            format!("RPC failed ({code}): {}", redact_sensitive(message))
        }
        ClientError::InvalidResponse { message } => {
            format!("invalid service response: {}", redact_sensitive(message))
        }
    }
}

/// Strips sensitive values from free-form text (Bearer tokens, key/value secrets).
pub fn redact_sensitive(text: &str) -> String {
    let mut result = text.to_owned();
    for prefix in [
        "Bearer ",
        "tenant_access_token=",
        "app_secret=",
        "approval_token=",
        "access_token=",
        "refresh_token=",
        "secret=",
        "token=",
        "token:",
    ] {
        result = redact_after_prefix(&result, prefix, true);
    }
    result
}

/// Case-insensitive (ASCII) analogue of `str::find`. `prefix` is expected to be ASCII;
/// any match therefore lands on a UTF-8 char boundary.
fn find_prefix(haystack: &str, prefix: &str, case_insensitive: bool) -> Option<usize> {
    if !case_insensitive {
        return haystack.find(prefix);
    }
    let hay = haystack.as_bytes();
    let pre = prefix.as_bytes();
    if pre.is_empty() {
        return Some(0);
    }
    if hay.len() < pre.len() {
        return None;
    }
    (0..=hay.len() - pre.len()).find(|&i| {
        hay[i..i + pre.len()]
            .iter()
            .zip(pre)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

/// Replaces the sensitive value following `prefix` with `[REDACTED]`. After locating the
/// prefix, any run of whitespace is skipped (and preserved) before the token, so extra
/// spaces cannot smuggle a token past redaction. The token runs until the next whitespace
/// or end of string; all other text is preserved.
fn redact_after_prefix(text: &str, prefix: &str, case_insensitive: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(idx) = find_prefix(rest, prefix, case_insensitive) {
        let after_prefix = idx + prefix.len();
        out.push_str(&rest[..after_prefix]);
        rest = &rest[after_prefix..];

        let ws_end = rest
            .char_indices()
            .find(|(_, c)| !c.is_whitespace())
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        out.push_str(&rest[..ws_end]);
        rest = &rest[ws_end..];

        let token_end = rest
            .char_indices()
            .find(|(_, c)| c.is_whitespace())
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        if token_end > 0 {
            out.push_str(REDACTED);
        }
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
        let input = "Bearer tok1 and tenant_access_token=sec2 app_secret=sec3 trailing";
        let out = redact_sensitive(input);
        assert!(!out.contains("tok1"));
        assert!(!out.contains("sec2"));
        assert!(!out.contains("sec3"));
        assert!(out.contains("Bearer [REDACTED]"));
        assert!(out.contains("tenant_access_token=[REDACTED]"));
        assert!(out.contains("app_secret=[REDACTED]"));
        assert!(out.contains("trailing"));
    }

    #[test]
    fn redact_sensitive_is_case_insensitive_for_bearer() {
        for input in ["bearer tok", "BEARER tok", "BeArEr tok"] {
            let out = redact_sensitive(input);
            assert!(!out.contains("tok"), "token leaked for {input:?}: {out}");
            assert!(
                out.contains("[REDACTED]"),
                "no redaction for {input:?}: {out}"
            );
        }
    }

    #[test]
    fn redact_sensitive_handles_extra_whitespace_after_prefix() {
        let bearer = redact_sensitive("Bearer  secret");
        assert!(!bearer.contains("secret"), "bearer token leaked: {bearer}");
        assert!(bearer.contains("[REDACTED]"));

        let kv = redact_sensitive("tenant_access_token= secret");
        assert!(!kv.contains("secret"), "kv token leaked: {kv}");
        assert!(kv.contains("[REDACTED]"));
    }

    #[test]
    fn format_client_error_redacts_token_in_endpoint() {
        let err = ClientError::Unreachable {
            endpoint: "http://host/?Bearer abc.def.ghi".to_owned(),
        };
        let formatted = format_client_error(&err);
        assert!(
            !formatted.contains("abc.def.ghi"),
            "endpoint token leaked: {formatted}"
        );
        assert!(formatted.contains("[REDACTED]"));
    }

    #[test]
    fn format_client_error_redacts_token_in_invalid_response() {
        let formatted = format_client_error(&ClientError::InvalidResponse {
            message: "invalid payload token=secret".to_owned(),
        });
        assert!(!formatted.contains("token=secret"));
        assert!(formatted.contains("token=[REDACTED]"));
    }
}
