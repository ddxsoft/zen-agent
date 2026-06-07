pub(crate) fn sanitize_prompt_text(value: &str) -> String {
    let mut sanitized = String::with_capacity(value.len());
    let mut token = String::new();

    for ch in value.chars() {
        if ch.is_whitespace() {
            if !token.is_empty() {
                sanitized.push_str(&sanitize_token(&token));
                token.clear();
            }
            sanitized.push(ch);
        } else {
            token.push(ch);
        }
    }
    if !token.is_empty() {
        sanitized.push_str(&sanitize_token(&token));
    }
    sanitized
}

pub(crate) fn sanitize_diagnostic_note(value: &str) -> String {
    sanitize_prompt_text(value)
}

pub fn sanitize_context_diagnostic_note_for_test(value: &str) -> String {
    sanitize_diagnostic_note(value)
}

fn sanitize_token(token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    if lower.starts_with("sk-") {
        return "[REDACTED]".to_owned();
    }

    let keyed_match = ["api_key=", "token=", "secret="]
        .into_iter()
        .filter_map(|key| lower.find(key).map(|index| (index, key.len())))
        .min_by_key(|(index, _)| *index);
    if let Some((index, key_len)) = keyed_match {
        let value_start = index + key_len;
        return format!("{}[REDACTED]", &token[..value_start]);
    }

    if let Some(index) = lower.find("=sk-") {
        return format!("{}=[REDACTED]", &token[..index]);
    }

    token.to_owned()
}
