use crate::session::workflow::prompt_sanitization::sanitize_prompt_text;

const TITLE_PROMPT_CHAR_LIMIT: usize = 40;

pub(crate) fn format_session_list_title(session_id: &str, first_prompt: Option<&str>) -> String {
    let session_code: String = session_id.chars().take(8).collect();
    let label = first_prompt
        .map(sanitize_prompt_text)
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty())
        .map(truncate_title_prompt)
        .unwrap_or_else(|| "新会话".to_owned());
    format!("{label} · {session_code}")
}

fn truncate_title_prompt(text: String) -> String {
    if text.chars().count() <= TITLE_PROMPT_CHAR_LIMIT {
        return text;
    }
    let mut truncated: String = text.chars().take(TITLE_PROMPT_CHAR_LIMIT).collect();
    truncated.push('…');
    truncated
}

#[cfg(test)]
mod tests {
    use super::format_session_list_title;

    #[test]
    fn empty_prompt_uses_new_session_and_first_eight_id_chars() {
        assert_eq!(
            format_session_list_title("44447af5-6003-4480-9ee6-e86b5204c373", None),
            "新会话 · 44447af5"
        );
    }

    #[test]
    fn blank_prompt_uses_new_session_label() {
        assert_eq!(
            format_session_list_title("44447af5-6003-4480-9ee6-e86b5204c373", Some("   \n\t")),
            "新会话 · 44447af5"
        );
    }

    #[test]
    fn first_prompt_is_collapsed_and_joined_with_short_id() {
        assert_eq!(
            format_session_list_title(
                "44447af5-6003-4480-9ee6-e86b5204c373",
                Some("  你好\n世界  ")
            ),
            "你好 世界 · 44447af5"
        );
    }

    #[test]
    fn long_prompt_is_truncated_to_40_chars() {
        let prompt =
            "一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十x";
        assert_eq!(prompt.chars().count(), 41);
        let title = format_session_list_title("abcdefgh-rest", Some(prompt));
        assert_eq!(
            title,
            "一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十… · abcdefgh"
        );
    }

    #[test]
    fn secret_tokens_are_redacted_before_truncation() {
        assert_eq!(
            format_session_list_title("44447af5-xxxx", Some("key sk-secret123")),
            "key [REDACTED] · 44447af5"
        );
    }

    #[test]
    fn short_session_id_is_used_in_full() {
        assert_eq!(format_session_list_title("abc", Some("hi")), "hi · abc");
    }
}
