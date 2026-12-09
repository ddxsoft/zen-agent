use crate::RestrictedReasonCode;

pub const TOOL_RESULT_MAX_BYTES: usize = 64 * 1024;
pub const TOOL_RESULT_HEAD_BYTES: usize = 48 * 1024;
pub const TOOL_RESULT_TAIL_MAX_BYTES: usize = 16 * 1024;
pub const TOOL_RESULT_TRUNCATION_MARKER_PREFIX: &str = "\n...[truncated original_bytes=";
pub const TOOL_RESULT_TRUNCATION_MARKER_SUFFIX: &str = "]...\n";

pub fn truncate_utf8_prefix(input: &str, max_bytes: usize) -> (&str, bool) {
    if input.len() <= max_bytes {
        return (input, false);
    }

    let mut end = max_bytes.min(input.len());
    while !input.is_char_boundary(end) {
        end -= 1;
    }
    (&input[..end], true)
}

pub fn truncate_utf8_suffix(input: &str, max_bytes: usize) -> (&str, bool) {
    if input.len() <= max_bytes {
        return (input, false);
    }

    let mut start = input.len() - max_bytes.min(input.len());
    while !input.is_char_boundary(start) {
        start += 1;
    }
    (&input[start..], true)
}

pub fn bound_tool_result_text(input: &str) -> (String, bool, usize) {
    let original_bytes = input.len();
    if original_bytes <= TOOL_RESULT_MAX_BYTES {
        return (input.to_owned(), false, original_bytes);
    }

    let marker = format!(
        "{TOOL_RESULT_TRUNCATION_MARKER_PREFIX}{original_bytes}{TOOL_RESULT_TRUNCATION_MARKER_SUFFIX}"
    );
    let head_budget = TOOL_RESULT_HEAD_BYTES.min(TOOL_RESULT_MAX_BYTES - marker.len());
    let (head, _) = truncate_utf8_prefix(input, head_budget);
    let remaining = TOOL_RESULT_MAX_BYTES - head.len() - marker.len();
    let tail_budget = remaining.min(TOOL_RESULT_TAIL_MAX_BYTES);
    let (tail, _) = truncate_utf8_suffix(input, tail_budget);

    let mut bounded = String::with_capacity(head.len() + marker.len() + tail.len());
    bounded.push_str(head);
    bounded.push_str(&marker);
    bounded.push_str(tail);
    debug_assert!(bounded.len() <= TOOL_RESULT_MAX_BYTES);
    (bounded, true, original_bytes)
}

pub fn restricted_omitted_marker(reason_code: RestrictedReasonCode) -> String {
    let code = match reason_code {
        RestrictedReasonCode::ProviderPayload => "provider_payload",
        RestrictedReasonCode::Credential => "credential",
        RestrictedReasonCode::AbsolutePath => "absolute_path",
        RestrictedReasonCode::ProviderError => "provider_error",
        RestrictedReasonCode::Unspecified => "unspecified",
    };
    format!("[omitted:{code}]")
}

pub fn redact_operator_text(value: &str) -> (String, bool) {
    let lower = value.to_ascii_lowercase();
    let sensitive_markers = [
        "tenant_access_token",
        "app_secret",
        "client_secret",
        "secret_access_key",
        "secret_key",
        "verification_token",
        "encrypt_key",
        "bearer ",
        "access_token",
        "api_key",
        "password",
        "secret",
        "secret=",
        "secret =",
        "secret:",
        "secret :",
        "\"secret\"",
        "'secret'",
    ];
    let has_url_credentials = value
        .split_once("://")
        .and_then(|(_, rest)| rest.split('/').next())
        .is_some_and(|authority| authority.contains('@'));
    let restricted = has_url_credentials
        || sensitive_markers
            .iter()
            .any(|marker| lower.contains(marker));
    if restricted {
        ("REDACTED".to_owned(), true)
    } else {
        (value.to_owned(), false)
    }
}

const CREDENTIAL_FIELDS: &str = "tenant_access_token|app_secret|client_secret|secret_access_key|secret_key|verification_token|encrypt_key|access_token|refresh_token|approval_token|api[_-]?key|password|secret|token";

fn credential_field(key: &str) -> bool {
    let normalized = key.to_ascii_lowercase().replace('-', "_");
    matches!(
        normalized.as_str(),
        "tenant_access_token"
            | "app_secret"
            | "client_secret"
            | "secret_access_key"
            | "secret_key"
            | "verification_token"
            | "encrypt_key"
            | "access_token"
            | "refresh_token"
            | "approval_token"
            | "api_key"
            | "apikey"
            | "password"
            | "secret"
            | "token"
    )
}

fn redact_json_credentials(value: &mut serde_json::Value) -> bool {
    let mut changed = false;
    match value {
        serde_json::Value::Object(fields) => {
            for (key, value) in fields {
                if credential_field(key) {
                    if value != "REDACTED" {
                        *value = "REDACTED".into();
                        changed = true;
                    }
                } else {
                    changed |= redact_json_credentials(value);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                changed |= redact_json_credentials(item);
            }
        }
        _ => {}
    }
    changed
}

/// Ordinary conversation preserves field-name discussion while masking credential values.
pub fn redact_conversation_text(value: &str) -> (String, bool) {
    use regex::{Captures, Regex};
    use std::sync::OnceLock;
    static ASSIGNMENT: OnceLock<Regex> = OnceLock::new();
    static BEARER: OnceLock<Regex> = OnceLock::new();
    static URL: OnceLock<Regex> = OnceLock::new();
    static KEY: OnceLock<Regex> = OnceLock::new();
    let mut text = value.to_owned();
    if let Ok(mut json) = serde_json::from_str::<serde_json::Value>(value) {
        if redact_json_credentials(&mut json) {
            text = json.to_string();
        }
    }
    let assignment = ASSIGNMENT.get_or_init(|| Regex::new(&format!(
        r#"(?i)((?-u:\b)(?:{CREDENTIAL_FIELDS})(?-u:\b)["'`]?\s*[:=]\s*)(\{{[\s\S]*|\[[\s\S]*|"(?:\\.|[^"\\])*"?|'(?:\\.|[^'\\])*'?|[^\s,;&}}\]\)<>]*)"#
    )).expect("constant credential assignment pattern"));
    text = assignment
        .replace_all(&text, |capture: &Captures<'_>| {
            let quote = capture[2]
                .chars()
                .next()
                .filter(|c| matches!(c, '\'' | '"'));
            match quote {
                Some(quote) => format!("{}{quote}REDACTED{quote}", &capture[1]),
                None => format!("{}REDACTED", &capture[1]),
            }
        })
        .into_owned();
    text = BEARER
        .get_or_init(|| {
            Regex::new(r#"(?i)((?-u:\b)bearer\s+)[^\s,;"\x27<>]+"#).expect("bearer pattern")
        })
        .replace_all(&text, "${1}REDACTED")
        .into_owned();
    text = URL
        .get_or_init(|| {
            Regex::new(r"(?i)((?-u:\b)[a-z][a-z0-9+.-]*://)[^/\s@]+@")
                .expect("credential URL pattern")
        })
        .replace_all(&text, "${1}REDACTED@")
        .into_owned();
    text = KEY
        .get_or_init(|| {
            Regex::new(r"(?-u:\b)(?:sk-|ghp_|github_pat_|xox[baprs]-)[A-Za-z0-9_-]*")
                .expect("credential key pattern")
        })
        .replace_all(&text, "REDACTED")
        .into_owned();
    if text.contains("PRIVATE KEY-----") {
        text = "REDACTED".into();
    }
    text = text
        .chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let changed = text != value;
    (text, changed)
}

/// Protect credential fields and embedded conversation strings in a structured output payload.
pub fn redact_conversation_json(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(fields) => serde_json::Value::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        if credential_field(key) && !value.is_null() {
                            "REDACTED".into()
                        } else {
                            redact_conversation_json(value)
                        },
                    )
                })
                .collect(),
        ),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(redact_conversation_json).collect())
        }
        serde_json::Value::String(text) => redact_conversation_text(text).0.into(),
        value => value.clone(),
    }
}

/// An unfinished URL authority may still be userinfo, so defer showing it until it ends.
pub fn redact_conversation_stream_text(value: &str) -> (String, bool) {
    redact_conversation_stream(value, "${1}REDACTED")
}

/// Withhold an unfinished URL authority from output that cannot rewrite earlier text.
pub fn redact_conversation_stream_prefix(value: &str) -> String {
    redact_conversation_stream(value, "${1}").0
}

fn redact_conversation_stream(value: &str, pending_authority_replacement: &str) -> (String, bool) {
    use std::sync::OnceLock;
    static PENDING_URL: OnceLock<regex::Regex> = OnceLock::new();
    let (text, changed) = redact_conversation_text(value);
    let pending = PENDING_URL.get_or_init(|| {
        regex::Regex::new(r"(?i)((?-u:\b)[a-z][a-z0-9+.-]*://)[^/\s]*$")
            .expect("pending URL authority pattern")
    });
    let safe = pending
        .replace_all(&text, pending_authority_replacement)
        .into_owned();
    let restricted = changed || safe != text;
    (safe, restricted)
}
