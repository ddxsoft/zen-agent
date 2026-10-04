use serde_json::Value;

const REDACTED: &str = "[REDACTED]";

pub(crate) fn redact_memory_text(value: &str) -> String {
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
