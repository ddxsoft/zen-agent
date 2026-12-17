use serde_json::Value;

const REDACTED: &str = "[REDACTED]";

pub fn redact_credential_text(value: &str) -> String {
    if let Ok(mut json @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(value) {
        if redact_json(&mut json) {
            return json.to_string();
        }
        return value.to_owned();
    }
    redact_text(value)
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

fn redact_json(value: &mut Value) -> bool {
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
                    changed |= redact_json(value);
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                changed |= redact_json(value);
            }
        }
        Value::String(text) => {
            let cleaned = redact_text(text);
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

fn redact_text(text: &str) -> String {
    let (url_redacted, _) = redact_presigned_urls(text);
    let text = url_redacted.as_str();
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    let mut index = 0;
    while index < text.len() {
        let range = credential_range(text, index).or_else(|| {
            (text
                .get(index..index + 3)
                .is_some_and(|v| v.eq_ignore_ascii_case("sk-"))
                && (index == 0 || !key_byte(text.as_bytes()[index - 1])))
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

fn is_url_delimiter(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            ',' | ';' | '}' | ')' | '"' | '\'' | '<' | '>' | '`' | '\\'
        )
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

fn redact_single_url(url: &str) -> (String, usize) {
    let Some((scheme, after_scheme)) = url.split_once("://") else {
        return (url.to_owned(), 0);
    };
    let mut count = 0usize;
    let (authority, after_authority) = match after_scheme.find(['/', '?', '#']) {
        Some(index) => (&after_scheme[..index], &after_scheme[index..]),
        None => (after_scheme, ""),
    };
    let mut redacted_authority = authority.to_owned();
    if let Some((userinfo, host)) = authority.rsplit_once('@') {
        if !userinfo.is_empty() && userinfo != REDACTED {
            redacted_authority = format!("{REDACTED}@{host}");
            count += 1;
        }
    }
    let (path_and_query, fragment) = match after_authority.find('#') {
        Some(index) => (&after_authority[..index], Some(&after_authority[index..])),
        None => (after_authority, None),
    };
    let (path, query) = match path_and_query.find('?') {
        Some(index) => (&path_and_query[..index], Some(&path_and_query[index + 1..])),
        None => (path_and_query, None),
    };
    let mut redacted_query = None;
    if let Some(query) = query {
        let has_azure_sig = query.split('&').any(|pair| {
            pair.split_once('=')
                .is_some_and(|(key, _)| key.eq_ignore_ascii_case("sig"))
        });
        let mut changed = false;
        let mut pairs = Vec::new();
        for pair in query.split('&') {
            if let Some((raw_key, value)) = pair.split_once('=') {
                let key = raw_key.to_ascii_lowercase();
                let sensitive = PRESIGNED_SENSITIVE_QUERY_KEYS.contains(&key.as_str())
                    || (has_azure_sig && matches!(key.as_str(), "se" | "sp" | "sv"));
                if sensitive && value != REDACTED {
                    pairs.push(format!("{raw_key}={REDACTED}"));
                    count += 1;
                    changed = true;
                    continue;
                }
            }
            pairs.push(pair.to_owned());
        }
        if changed {
            redacted_query = Some(pairs.join("&"));
        }
    }
    let mut out = String::with_capacity(url.len() + 32);
    out.push_str(scheme);
    out.push_str("://");
    out.push_str(&redacted_authority);
    out.push_str(path);
    if let Some(query) = redacted_query.as_deref().or(query) {
        out.push('?');
        out.push_str(query);
    }
    if let Some(fragment) = fragment {
        out.push_str(fragment);
    }
    (out, count)
}

pub fn redact_presigned_urls(text: &str) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut copied = 0usize;
    let mut search = 0usize;
    let mut count = 0usize;
    while let Some(start) = find_next_url_start(bytes, search) {
        let mut end = start;
        for ch in text[start..].chars() {
            if is_url_delimiter(ch) {
                break;
            }
            end += ch.len_utf8();
        }
        if end <= start {
            break;
        }
        output.push_str(&text[copied..start]);
        let (redacted_url, url_count) = redact_single_url(&text[start..end]);
        output.push_str(&redacted_url);
        count += url_count;
        copied = end;
        search = end;
    }
    output.push_str(&text[copied..]);
    (output, count)
}
