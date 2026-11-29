//! Shared metadata safety, redaction, and UTF-8 truncation helpers for skills.

pub fn truncate_utf8_bytes(value: &str, max_bytes: usize) -> &str {
    if value.len() <= max_bytes {
        return value;
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

pub fn truncate_utf8_chars(value: &str, max_chars: usize) -> &str {
    match value.char_indices().nth(max_chars) {
        Some((idx, _)) => &value[..idx],
        None => value,
    }
}

pub fn is_absolute_path_lexically(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let bytes = trimmed.as_bytes();
    trimmed == "/"
        || (trimmed.starts_with('/') && trimmed[1..].contains('/'))
        || trimmed.starts_with("\\\\")
        || trimmed.to_ascii_lowercase().starts_with("file:///")
        || (bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/'))
}

pub fn contains_host_absolute_path(value: &str) -> bool {
    is_absolute_path_lexically(value)
        || value.contains("\\\\")
        || value.to_ascii_lowercase().contains("file:///")
        || value.as_bytes().windows(3).any(|window| {
            matches!(
                window,
                [drive, b':', separator]
                    if drive.is_ascii_alphabetic() && matches!(separator, b'\\' | b'/')
            )
        })
        || value
            .as_bytes()
            .windows(2)
            .enumerate()
            .any(|(index, window)| {
                if !matches!(window, [b'/', next] if next.is_ascii_alphanumeric()) {
                    return false;
                }
                let at_boundary = index == 0
                    || matches!(
                        value.as_bytes()[index - 1],
                        b' ' | b'\t'
                            | b'\n'
                            | b'\r'
                            | b':'
                            | b'='
                            | b'('
                            | b'['
                            | b'{'
                            | b'\''
                            | b'"'
                    );
                if !at_boundary {
                    return false;
                }
                // Require at least two path segments (e.g. /var/log, /etc/passwd) so single-segment
                // slash commands like `/skill` or `/help` are not misclassified as filesystem paths.
                let token_end = value[index..]
                    .find(|c: char| {
                        c.is_whitespace() || matches!(c, ')' | ']' | '}' | '\'' | '"' | ',' | ';')
                    })
                    .map(|offset| index + offset)
                    .unwrap_or(value.len());
                let token = &value[index..token_end];
                token[1..].contains('/')
            })
}

pub fn contains_secret_assignment_or_literal(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if [
        "bearer ",
        "sk-",
        "ghp_",
        "github_pat_",
        "akia",
        "-----begin ",
    ]
    .iter()
    .any(|prefix| lower.contains(prefix))
    {
        return true;
    }
    for key in [
        "token",
        "secret",
        "password",
        "credential",
        "api_key",
        "apikey",
    ] {
        let mut rest = lower.as_str();
        while let Some(pos) = rest.find(key) {
            let after = &rest[pos + key.len()..];
            let trimmed = after.trim_start_matches([' ', '\t']);
            if let Some(val_part) = trimmed
                .strip_prefix('=')
                .or_else(|| trimmed.strip_prefix(':'))
            {
                if !val_part.trim().is_empty() {
                    return true;
                }
            }
            rest = after;
        }
    }
    false
}

pub fn looks_like_evidence_or_diagnostic_payload(value: &str) -> bool {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    (trimmed.starts_with('{')
        && trimmed.ends_with('}')
        && ["\"diagnostic\"", "\"evidence\"", "\"payload\""]
            .iter()
            .any(|marker| lower.contains(marker)))
        || lower.contains("raw evidence")
        || lower.contains("raw_prompt")
        || lower.contains("tool_output")
        || lower.contains("linked_file")
}

pub fn contains_forbidden_skill_metadata_content(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let normalized: String = lower
        .bytes()
        .filter(|byte| byte.is_ascii_alphanumeric())
        .map(char::from)
        .collect();
    contains_host_absolute_path(value)
        || looks_like_evidence_or_diagnostic_payload(value)
        || contains_secret_assignment_or_literal(value)
        || ["linkedfile", "rawprompt", "tooloutput", "cachekey"]
            .iter()
            .any(|marker| normalized.contains(marker))
}

pub fn sanitize_skill_metadata_text(value: &str, max_bytes: usize) -> String {
    if contains_forbidden_skill_metadata_content(value) {
        return "[redacted]".to_owned();
    }
    let clean: String = value
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    truncate_utf8_bytes(clean.trim(), max_bytes).to_owned()
}
