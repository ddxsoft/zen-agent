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
