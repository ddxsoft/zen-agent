use serde_json::Value;

const REDACTED: &str = "[REDACTED]";

pub fn redact_credential_text(value: &str) -> String {
    if let Ok(mut json @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(value) {
        if redact_json(&mut json, 0) {
            return json.to_string();
        }
        return value.to_owned();
    }
    redact_text(value)
}

/// Metadata-safe credential redaction for attacker-influenced identifiers
/// (server ids, tool names, display names). Unlike free-form text redaction,
/// known token prefixes are also redacted when embedded after separators such
/// as `_` or `-` inside an identifier.
pub fn redact_metadata_text(value: &str) -> String {
    let base = redact_credential_text(value);
    const PREFIXES: [&str; 7] = [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "sk-",
    ];
    let mut output = String::with_capacity(base.len());
    let mut index = 0;
    while index < base.len() {
        let rest = &base[index..];
        if let Some(prefix) = PREFIXES.iter().find(|prefix| rest.starts_with(**prefix)) {
            let boundary_ok = base[..index]
                .chars()
                .next_back()
                .is_none_or(|ch| !ch.is_ascii_alphanumeric());
            if boundary_ok {
                let mut end = prefix.len();
                for ch in rest[end..].chars() {
                    if !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')) {
                        break;
                    }
                    end += ch.len_utf8();
                }
                if end.saturating_sub(prefix.len()) >= 4 {
                    output.push_str(REDACTED);
                    index += end;
                    continue;
                }
            }
        }
        let ch = rest.chars().next().expect("within text");
        output.push(ch);
        index += ch.len_utf8();
    }
    output
}

fn sensitive_key(key: &str) -> bool {
    [
        "api_key",
        "api-key",
        "token",
        "secret",
        "password",
        "authorization",
    ]
    .iter()
    .any(|candidate| key.eq_ignore_ascii_case(candidate))
}

fn redact_json(value: &mut Value, depth: usize) -> bool {
    let mut changed = false;
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                if sensitive_key(key) {
                    if value.as_str() != Some(REDACTED) {
                        *value = Value::String(REDACTED.to_owned());
                        changed = true;
                    }
                } else {
                    changed |= redact_json(value, depth + 1);
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                changed |= redact_json(value, depth + 1);
            }
        }
        Value::String(text) => {
            let mut cleaned = redact_text(text);
            if depth < 4 {
                let trimmed = cleaned.trim_start();
                if trimmed.starts_with('{') || trimmed.starts_with('[') {
                    if let Ok(mut nested) = serde_json::from_str::<Value>(&cleaned) {
                        if redact_json(&mut nested, depth + 1) {
                            if let Ok(serialized) = serde_json::to_string(&nested) {
                                cleaned = serialized;
                            }
                        }
                    }
                }
            }
            changed = cleaned != *text;
            *text = cleaned;
        }
        _ => {}
    }
    changed
}

fn key_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

fn skip_space(text: &str, mut index: usize) -> usize {
    while let Some(ch) = text[index..].chars().next() {
        if !ch.is_whitespace() {
            break;
        }
        index += ch.len_utf8();
    }
    index
}

fn token_end(text: &str, start: usize) -> usize {
    let mut end = start;
    for ch in text[start..].chars() {
        if ch.is_whitespace() || matches!(ch, ',' | ';' | '}' | ']' | ')' | '"' | '\'') {
            break;
        }
        end += ch.len_utf8();
    }
    end
}

fn credential_range(text: &str, index: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    if index > 0 && key_byte(bytes[index - 1]) {
        return None;
    }
    let quote = bytes
        .get(index)
        .copied()
        .filter(|b| matches!(b, b'"' | b'\''));
    let start = index + usize::from(quote.is_some());
    let mut end = start;
    while bytes.get(end).is_some_and(|b| key_byte(*b)) {
        end += 1;
    }
    let key = text.get(start..end)?;
    if !sensitive_key(key) {
        return None;
    }
    if let Some(quote) = quote {
        if bytes.get(end) != Some(&quote) {
            return None;
        }
        end += 1;
    }
    end = skip_space(text, end);
    if !bytes.get(end).is_some_and(|b| matches!(b, b':' | b'=')) {
        return None;
    }
    let start = skip_space(text, end + 1);
    if start == text.len() {
        return None;
    }
    if text[start..].starts_with(REDACTED) {
        return Some((start, start + REDACTED.len()));
    }
    if let Some(quote) = bytes
        .get(start)
        .copied()
        .filter(|b| matches!(b, b'"' | b'\''))
    {
        let mut end = start + 1;
        while end < bytes.len() {
            if bytes[end] == quote {
                return Some((start + 1, end));
            }
            if bytes[end] == b'\\' && end + 1 < bytes.len() {
                end += 1;
            }
            end += 1;
        }
        return Some((start + 1, text.len()));
    }
    let mut value_start = start;
    if key.eq_ignore_ascii_case("authorization")
        && text
            .get(start..start + 6)
            .is_some_and(|v| v.eq_ignore_ascii_case("bearer"))
        && text[start + 6..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
    {
        value_start = skip_space(text, start + 6);
    }
    let end = if text[value_start..].starts_with(REDACTED) {
        value_start + REDACTED.len()
    } else {
        token_end(text, value_start)
    };
    Some((start, end))
}

fn bearer_token_range(text: &str, index: usize) -> Option<(usize, usize)> {
    if index > 0 && key_byte(text.as_bytes()[index - 1]) {
        return None;
    }
    let rest = text.get(index..)?;
    let bytes = rest.as_bytes();
    if bytes.len() < 7 || !bytes[..6].eq_ignore_ascii_case(b"bearer") {
        return None;
    }
    let next = rest[6..].chars().next()?;
    if !next.is_whitespace() {
        return None;
    }
    let value_start = skip_space(text, index + 6);
    if value_start >= text.len() {
        return None;
    }
    let end = if text[value_start..].starts_with(REDACTED) {
        value_start + REDACTED.len()
    } else {
        token_end(text, value_start)
    };
    (end > value_start).then_some((value_start, end))
}

fn redact_text(text: &str) -> String {
    let (url_redacted, _) = redact_presigned_urls(text);
    let text = url_redacted.as_str();
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    let mut index = 0;
    while index < text.len() {
        let range = credential_range(text, index)
            .or_else(|| bearer_token_range(text, index))
            .or_else(|| {
                (text
                    .get(index..index + 3)
                    .is_some_and(|v| v.eq_ignore_ascii_case("sk-"))
                    && (index == 0 || !key_byte(text.as_bytes()[index - 1])))
                .then(|| (index, token_end(text, index)))
            })
            .or_else(|| {
                let rest = text.get(index..)?;
                let matched = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"]
                    .iter()
                    .any(|prefix| rest.starts_with(prefix));
                (matched && (index == 0 || !key_byte(text.as_bytes()[index - 1])))
                    .then(|| (index, token_end(text, index)))
            });
        if let Some((start, end)) = range.filter(|(start, end)| end > start) {
            output.push_str(&text[copied..start]);
            output.push_str(REDACTED);
            copied = end;
            index = end;
        } else {
            index += text[index..]
                .chars()
                .next()
                .expect("within text")
                .len_utf8();
        }
    }
    output.push_str(&text[copied..]);
    output
}

#[cfg(test)]
mod presigned_url_tests {
    use super::*;

    #[test]
    fn metadata_redaction_catches_embedded_tokens_without_corrupting_task_ids() {
        let input = "mcp.writer.write_doc_ghp_abcdefghijklmnopqrstuvwxyz0123456789 foo_sk-live-secret task-1 risk-report";
        let redacted = redact_metadata_text(input);
        assert!(!redacted.contains("ghp_"), "{redacted}");
        assert!(!redacted.contains("sk-live-secret"), "{redacted}");
        assert!(redacted.contains("[REDACTED]"), "{redacted}");
        assert!(redacted.contains("task-1"), "{redacted}");
        assert!(redacted.contains("risk-report"), "{redacted}");
        assert_eq!(redact_metadata_text(&redacted), redacted);
    }

    #[test]
    fn redacts_oss_presigned_query_parameters_but_keeps_path_and_processing_param() {
        let input = "https://bucket.oss-cn-beijing.aliyuncs.com/shot3.mp4?OSSAccessKeyId=LTAI5tXXXX&Expires=1799999999&Signature=abc%2Fdef%3D&security-token=CAIS...&x-oss-process=video";
        let (redacted, count) = redact_presigned_urls(input);
        assert_eq!(
            redacted,
            "https://bucket.oss-cn-beijing.aliyuncs.com/shot3.mp4?OSSAccessKeyId=[REDACTED]&Expires=[REDACTED]&Signature=[REDACTED]&security-token=[REDACTED]&x-oss-process=video"
        );
        assert_eq!(count, 4);
        let (again, second_count) = redact_presigned_urls(&redacted);
        assert_eq!(again, redacted);
        assert_eq!(second_count, 0);
    }

    #[test]
    fn redacts_aws_s3_presigned_query_parameters() {
        let input = "https://s3.amazonaws.com/b/k.png?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIA...&X-Amz-Signature=deadbeef&X-Amz-Security-Token=tok";
        let (redacted, count) = redact_presigned_urls(input);
        assert_eq!(
            redacted,
            "https://s3.amazonaws.com/b/k.png?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=[REDACTED]&X-Amz-Signature=[REDACTED]&X-Amz-Security-Token=[REDACTED]"
        );
        assert_eq!(count, 3);
    }

    #[test]
    fn redacts_azure_sas_only_when_sig_is_present_and_redacts_userinfo() {
        let sas = "https://acct.blob.core.windows.net/c/file?sig=abc&se=2026-01-01&sp=r&sv=2022-11-02&sr=b";
        let (redacted, count) = redact_presigned_urls(sas);
        assert_eq!(
            redacted,
            "https://acct.blob.core.windows.net/c/file?sig=[REDACTED]&se=[REDACTED]&sp=[REDACTED]&sv=[REDACTED]&sr=b"
        );
        assert_eq!(count, 4);

        let plain = "https://studio.local/projects/p1?shot=3&page=2&sp=1";
        let (unchanged, plain_count) = redact_presigned_urls(plain);
        assert_eq!(unchanged, plain);
        assert_eq!(plain_count, 0);

        let userinfo = "https://alice:hunter2@media.internal/clip.mp4";
        let (redacted_userinfo, userinfo_count) = redact_presigned_urls(userinfo);
        assert_eq!(redacted_userinfo, "https://[REDACTED]@media.internal/clip.mp4");
        assert_eq!(userinfo_count, 1);
        let (again, again_count) = redact_presigned_urls(&redacted_userinfo);
        assert_eq!(again, redacted_userinfo);
        assert_eq!(again_count, 0);
    }

    #[test]
    fn credential_text_redaction_covers_presigned_urls_and_is_idempotent() {
        let input = "download https://bucket.oss-cn-beijing.aliyuncs.com/shot3.mp4?Signature=abc%2Fdef%3D&x-oss-process=video ok";
        let once = redact_credential_text(input);
        let twice = redact_credential_text(&once);
        assert_eq!(once, twice);
        assert!(once
            .contains("https://bucket.oss-cn-beijing.aliyuncs.com/shot3.mp4?Signature=[REDACTED]&x-oss-process=video"));
        assert!(!once.contains("abc%2Fdef%3D"));
    }

    #[test]
    fn preserves_semicolon_and_comma_url_characters_while_redacting_signature() {
        let input = "https://h/p;v?Signature=abc&x=1,2";
        let (redacted, count) = redact_presigned_urls(input);
        assert_eq!(redacted, "https://h/p;v?Signature=[REDACTED]&x=1,2");
        assert_eq!(count, 1);
        for input in [
            "https://h/p?x=1;Signature=abc",
            "https://h/p?x=1,Signature=abc",
        ] {
            let (redacted, count) = redact_presigned_urls(input);
            assert!(
                redacted.contains("Signature=[REDACTED]"),
                "{redacted}"
            );
            assert_eq!(count, 1);
        }
        for input in [
            "https://h/p?Signature=abc,def",
            "https://h/p?Signature=abc;def",
            "https://h/p?token=abc,def",
        ] {
            let (redacted, count) = redact_presigned_urls(input);
            assert!(!redacted.contains("abc,def"), "{redacted}");
            assert!(!redacted.contains("abc;def"), "{redacted}");
            assert!(redacted.contains("[REDACTED]"), "{redacted}");
            assert_eq!(count, 1);
        }
        let raw = b"https://h/p?x=\xff&Signature=abc";
        let (bytes, byte_count) = redact_presigned_urls_bytes(raw);
        let lossy = String::from_utf8_lossy(&bytes);
        assert_eq!(byte_count, 1);
        assert!(lossy.contains("Signature=[REDACTED]"), "{lossy}");
        assert!(!lossy.contains("Signature=abc"), "{lossy}");
    }

    #[test]
    fn redacts_signatures_in_media_urls_with_parentheses_and_encoded_keys() {
        for (input, expected) in [
            (
                "https://media.test/scene(1).mp4?sig=fixture",
                "https://media.test/scene(1).mp4?sig=[REDACTED]",
            ),
            (
                "https://media.test/scene.mp4?sig=fixture(1)&format=mp4",
                "https://media.test/scene.mp4?sig=[REDACTED]&format=mp4",
            ),
            (
                "https://media.test/scene.mp4?%73ig=fixture&se=tomorrow",
                "https://media.test/scene.mp4?%73ig=[REDACTED]&se=[REDACTED]",
            ),
        ] {
            let (redacted, count) = redact_presigned_urls(input);
            assert_eq!(redacted, expected);
            assert!(count > 0);
            assert_eq!(redact_presigned_urls(&redacted), (redacted.clone(), 0));
        }
    }

    #[test]
    fn preserves_markdown_link_boundaries() {
        let input = "[one](https://media.test/scene(1).mp4?sig=fixture#frame)[two](https://media.test/scene-2.mp4?sig=fixture)";
        let (redacted, count) = redact_presigned_urls(input);
        assert_eq!(
            redacted,
            "[one](https://media.test/scene(1).mp4?sig=[REDACTED]#frame)[two](https://media.test/scene-2.mp4?sig=[REDACTED])",
        );
        assert_eq!(count, 2);
    }

    #[test]
    fn unicode_whitespace_separates_adjacent_urls() {
        let input = "https://a/p\u{00A0}https://alice:hunter2@b/x";
        let (redacted, count) = redact_presigned_urls(input);
        assert_eq!(redacted, "https://a/p\u{00A0}https://[REDACTED]@b/x");
        assert_eq!(count, 1);
    }

    #[test]
    fn nested_json_escaped_urls_are_redacted_at_multiple_levels() {
        let input = r#"{"output_json":"{\"download\":\"https:\\/\\/bucket.oss-cn-beijing.aliyuncs.com\\/shot3.mp4?OSSAccessKeyId=LTAI5tXXXX\\u0026Signature=abc%2Fdef%3D\"}"}"#;
        let once = redact_credential_text(input);
        let twice = redact_credential_text(&once);
        assert_eq!(once, twice);
        assert!(!once.contains("LTAI5tXXXX"), "{once}");
        assert!(!once.contains("abc%2Fdef%3D"), "{once}");
        let outer: serde_json::Value = serde_json::from_str(&once).expect("outer json");
        let inner: serde_json::Value =
            serde_json::from_str(outer["output_json"].as_str().expect("inner string"))
                .expect("inner json");
        let url = inner["download"].as_str().expect("download");
        assert!(url.contains("OSSAccessKeyId=[REDACTED]"), "{url}");
        assert!(url.contains("Signature=[REDACTED]"), "{url}");
    }

    #[test]
    fn redacts_nested_url_query_values_and_handles_non_utf8_bytes() {
        let nested = "https://redirect.local/?next=https://bucket.oss-cn-beijing.aliyuncs.com/shot3.mp4?Signature=abc&page=2";
        let (redacted, count) = redact_presigned_urls(nested);
        assert!(!redacted.contains("Signature=abc"), "{redacted}");
        assert!(redacted.contains("Signature=[REDACTED]"), "{redacted}");
        assert!(count >= 1);

        let raw = b"\xff https://bucket.oss-cn-beijing.aliyuncs.com/shot3.mp4?Signature=abc \xfe";
        let (bytes, byte_count) = redact_presigned_urls_bytes(raw);
        let lossy = String::from_utf8_lossy(&bytes);
        assert_eq!(byte_count, 1);
        assert!(!lossy.contains("Signature=abc"), "{lossy}");
        assert!(lossy.contains("Signature=[REDACTED]"));
        assert_eq!(bytes.first().copied(), Some(0xff));
        assert_eq!(bytes.last().copied(), Some(0xfe));
    }

    #[test]
    fn credential_text_redaction_covers_bare_bearer_tokens() {
        let redacted = redact_credential_text("provider failed with Bearer abc.def-ghi trailing");
        assert!(redacted.contains("Bearer [REDACTED]"), "{redacted}");
        assert!(!redacted.contains("abc.def-ghi"), "{redacted}");
        assert!(redacted.contains("trailing"), "{redacted}");
        let cjk = redact_credential_text("中文路径前缀 Bearer tok-123 后缀");
        assert!(cjk.contains("Bearer [REDACTED]"), "{cjk}");
        assert!(!cjk.contains("tok-123"), "{cjk}");
    }

    #[test]
    fn credential_text_redaction_covers_json_escaped_presigned_urls() {
        let input = r#"{"url":"https:\/\/bucket.oss-cn-beijing.aliyuncs.com\/shot3.mp4?OSSAccessKeyId=LTAI5tXXXX\u0026Signature=abc%2Fdef%3D\u0026x-oss-process=video"}"#;
        let once = redact_credential_text(input);
        let twice = redact_credential_text(&once);
        assert_eq!(once, twice);
        let value: serde_json::Value = serde_json::from_str(&once).expect("json");
        let url = value["url"].as_str().expect("url");
        assert!(url.contains("OSSAccessKeyId=[REDACTED]"), "{url}");
        assert!(url.contains("Signature=[REDACTED]"), "{url}");
        assert!(url.contains("x-oss-process=video"), "{url}");
        assert!(!once.contains("LTAI5tXXXX"));
        assert!(!once.contains("abc%2Fdef%3D"));
    }
}

const PRESIGNED_SENSITIVE_QUERY_KEYS: &[&str] = &[
    "ossaccesskeyid",
    "signature",
    "expires",
    "security-token",
    "x-oss-signature",
    "x-oss-credential",
    "x-oss-security-token",
    "x-amz-signature",
    "x-amz-credential",
    "x-amz-security-token",
    "awsaccesskeyid",
    "sig",
    "access_token",
    "token",
    "auth",
    "api_key",
    "apikey",
    "key",
];

fn url_scheme_len_at(bytes: &[u8], index: usize) -> Option<usize> {
    let rest = &bytes[index..];
    if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"https://") {
        Some(8)
    } else if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case(b"http://") {
        Some(7)
    } else {
        None
    }
}

fn is_url_delimiter_char(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '}' | '"' | '\'' | '<' | '>' | '`' | '\\')
}

fn char_at(bytes: &[u8], index: usize) -> Option<(char, usize)> {
    let first = *bytes.get(index)?;
    if first < 0x80 {
        return Some((first as char, 1));
    }
    let width = if first & 0xE0 == 0xC0 {
        2
    } else if first & 0xF0 == 0xE0 {
        3
    } else if first & 0xF8 == 0xF0 {
        4
    } else {
        return None;
    };
    let slice = bytes.get(index..index + width)?;
    std::str::from_utf8(slice)
        .ok()
        .and_then(|text| text.chars().next())
        .map(|ch| (ch, width))
}

fn find_next_url_start(bytes: &[u8], from: usize) -> Option<usize> {
    let mut index = from;
    while index < bytes.len() {
        if url_scheme_len_at(bytes, index).is_some()
            && (index == 0 || !key_byte(bytes[index - 1]))
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn split_once_byte(slice: &[u8], needle: u8) -> Option<(&[u8], &[u8])> {
    let index = slice.iter().position(|byte| *byte == needle)?;
    Some((&slice[..index], &slice[index + 1..]))
}

fn normalized_query_key(mut bytes: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(bytes.len());
    while let Some((&byte, rest)) = bytes.split_first() {
        if let (b'%', [high, low, remaining @ ..]) = (byte, rest) {
            if let (Some(high), Some(low)) =
                ((*high as char).to_digit(16), (*low as char).to_digit(16))
            {
                key.push(((high * 16 + low) as u8).to_ascii_lowercase());
                bytes = remaining;
                continue;
            }
        }
        key.push(byte.to_ascii_lowercase());
        bytes = rest;
    }
    key
}

fn looks_like_query_param(bytes: &[u8]) -> bool {
    let mut index = 0usize;
    while index < bytes.len()
        && (bytes[index].is_ascii_alphanumeric()
            || matches!(bytes[index], b'_' | b'-' | b'.' | b'%'))
    {
        index += 1;
    }
    index > 0 && bytes.get(index) == Some(&b'=')
}

fn join_query_pairs_with_separators(pairs: &[(Vec<u8>, u8)]) -> Vec<u8> {
    let mut joined = Vec::with_capacity(pairs.iter().map(|(pair, _)| pair.len() + 1).sum());
    for (pair, separator) in pairs {
        joined.extend_from_slice(pair);
        if *separator != 0 {
            joined.push(*separator);
        }
    }
    joined
}

fn redact_single_url_bytes(url: &[u8], depth: usize) -> (Vec<u8>, usize) {
    let Some(sep) = find_subslice(url, b"://") else {
        return (url.to_vec(), 0);
    };
    let mut count = 0usize;
    let scheme = &url[..sep];
    let after_scheme = &url[sep + 3..];
    let authority_end = after_scheme
        .iter()
        .position(|byte| matches!(byte, b'/' | b'?' | b'#'))
        .unwrap_or(after_scheme.len());
    let (authority, after_authority) = after_scheme.split_at(authority_end);
    let mut redacted_authority = authority.to_vec();
    if let Some(at) = authority.iter().rposition(|byte| *byte == b'@') {
        let userinfo = &authority[..at];
        if !userinfo.is_empty() && userinfo != REDACTED.as_bytes() {
            let mut rebuilt = Vec::new();
            rebuilt.extend_from_slice(REDACTED.as_bytes());
            rebuilt.push(b'@');
            rebuilt.extend_from_slice(&authority[at + 1..]);
            redacted_authority = rebuilt;
            count += 1;
        }
    }
    let (path_and_query, fragment) = match after_authority
        .iter()
        .position(|byte| *byte == b'#')
    {
        Some(index) => (&after_authority[..index], Some(&after_authority[index..])),
        None => (after_authority, None),
    };
    let (path, query) = match path_and_query
        .iter()
        .position(|byte| *byte == b'?')
    {
        Some(index) => (
            &path_and_query[..index],
            Some(&path_and_query[index + 1..]),
        ),
        None => (path_and_query, None),
    };
    let mut redacted_path = path.to_vec();
    if depth < 4 && find_scheme_in_bytes(&redacted_path).is_some() {
        let (nested_path, nested_path_count) =
            redact_presigned_urls_bytes_depth(&redacted_path, depth + 1);
        if nested_path_count > 0 {
            redacted_path = nested_path;
            count += nested_path_count;
        }
    }
    let mut redacted_query: Option<Vec<u8>> = None;
    if let Some(query) = query {
        let mut raw_pairs: Vec<(Vec<u8>, u8)> = Vec::new();
        let mut pair_start = 0usize;
        let mut index = 0usize;
        while index < query.len() {
            let byte = query[index];
            let separator = byte == b'&'
                || ((byte == b';' || byte == b',')
                    && looks_like_query_param(&query[index + 1..]));
            if separator {
                raw_pairs.push((query[pair_start..index].to_vec(), byte));
                pair_start = index + 1;
            }
            index += 1;
        }
        raw_pairs.push((query[pair_start..].to_vec(), 0));
        let has_azure_sig = raw_pairs.iter().any(|(pair, _)| {
            split_once_byte(pair, b'=')
                .is_some_and(|(key, _)| normalized_query_key(key) == b"sig")
        });
        let mut changed = false;
        let mut pairs: Vec<(Vec<u8>, u8)> = Vec::new();
        for (pair, separator) in &raw_pairs {
            let mut replaced = false;
            if let Some((raw_key, value)) = split_once_byte(pair, b'=') {
                let key = normalized_query_key(raw_key);
                let sensitive = PRESIGNED_SENSITIVE_QUERY_KEYS
                    .iter()
                    .any(|candidate| candidate.as_bytes() == key.as_slice())
                    || (has_azure_sig
                        && (key.as_slice() == b"se"
                            || key.as_slice() == b"sp"
                            || key.as_slice() == b"sv"));
                if sensitive && value != REDACTED.as_bytes() {
                    let mut replacement = Vec::new();
                    replacement.extend_from_slice(raw_key);
                    replacement.push(b'=');
                    replacement.extend_from_slice(REDACTED.as_bytes());
                    pairs.push((replacement, *separator));
                    count += 1;
                    changed = true;
                    replaced = true;
                } else if !sensitive && depth < 4 && find_scheme_in_bytes(value).is_some() {
                    let (nested, nested_count) = redact_presigned_urls_bytes_depth(value, depth + 1);
                    if nested_count > 0 {
                        let mut replacement = Vec::new();
                        replacement.extend_from_slice(raw_key);
                        replacement.push(b'=');
                        replacement.extend_from_slice(&nested);
                        pairs.push((replacement, *separator));
                        count += nested_count;
                        changed = true;
                        replaced = true;
                    }
                }
            }
            if !replaced {
                pairs.push((pair.clone(), *separator));
            }
        }
        if changed {
            redacted_query = Some(join_query_pairs_with_separators(&pairs));
        }
    }
    let mut out = Vec::with_capacity(url.len() + 32);
    out.extend_from_slice(scheme);
    out.extend_from_slice(b"://");
    out.extend_from_slice(&redacted_authority);
    out.extend_from_slice(&redacted_path);
    if let Some(query) = redacted_query.as_deref().or(query) {
        out.push(b'?');
        out.extend_from_slice(query);
    }
    if let Some(fragment) = fragment {
        out.extend_from_slice(fragment);
    }
    (out, count)
}

fn find_scheme_in_bytes(bytes: &[u8]) -> Option<usize> {
    (0..bytes.len()).find(|index| url_scheme_len_at(bytes, *index).is_some())
}

fn redact_presigned_urls_bytes_depth(bytes: &[u8], depth: usize) -> (Vec<u8>, usize) {
    let mut output = Vec::with_capacity(bytes.len());
    let mut copied = 0usize;
    let mut search = 0usize;
    let mut count = 0usize;
    while let Some(start) = find_next_url_start(bytes, search) {
        let mut end = start;
        let wrapped = start > 0 && bytes[start - 1] == b'(';
        let mut parentheses = 0usize;
        while end < bytes.len() {
            let Some((ch, width)) = char_at(bytes, end) else {
                end += 1;
                continue;
            };
            if is_url_delimiter_char(ch) {
                break;
            }
            if wrapped {
                if ch == '(' {
                    parentheses += 1;
                } else if ch == ')' && parentheses > 0 {
                    parentheses -= 1;
                } else if ch == ')'
                    && char_at(bytes, end + width).is_none_or(|(next, _)| {
                        is_url_delimiter_char(next) || matches!(next, '[' | ')')
                    })
                {
                    break;
                }
            }
            end += width;
        }
        if end <= start {
            break;
        }
        output.extend_from_slice(&bytes[copied..start]);
        let (redacted, url_count) = redact_single_url_bytes(&bytes[start..end], depth);
        output.extend_from_slice(&redacted);
        count += url_count;
        copied = end;
        search = end;
    }
    output.extend_from_slice(&bytes[copied..]);
    (output, count)
}

pub fn redact_presigned_urls_bytes(bytes: &[u8]) -> (Vec<u8>, usize) {
    redact_presigned_urls_bytes_depth(bytes, 0)
}

pub fn redact_presigned_urls(text: &str) -> (String, usize) {
    let (bytes, count) = redact_presigned_urls_bytes(text.as_bytes());
    let output = String::from_utf8(bytes).unwrap_or_else(|error| {
        String::from_utf8_lossy(error.as_bytes()).into_owned()
    });
    (output, count)
}
