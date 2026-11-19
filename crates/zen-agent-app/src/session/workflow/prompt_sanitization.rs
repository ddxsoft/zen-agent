pub(crate) fn sanitize_prompt_text(value: &str) -> String {
    crate::memory::workflow::redaction::redact_memory_text(value)
}

pub(crate) fn sanitize_diagnostic_note(value: &str) -> String {
    sanitize_prompt_text(value)
}

#[cfg(test)]
mod tests {
    use super::sanitize_diagnostic_note;
    #[test]
    fn context_diagnostics_do_not_expose_raw_secret_like_values() {
        let note = sanitize_diagnostic_note("recovery=sk-live-m3-secret token=m3-secret-value");

        assert!(!note.contains("sk-live-m3-secret"));
        assert!(!note.contains("token=m3-secret-value"));
        assert!(note.contains("[REDACTED]"));
    }

    #[test]
    fn redaction_is_idempotent_for_an_already_redacted_bearer() {
        let value = "Authorization: Bearer [REDACTED]";
        let once = sanitize_diagnostic_note(value);
        assert_eq!(once, "Authorization: [REDACTED]");
        assert_eq!(sanitize_diagnostic_note(&once), once);
    }

    #[test]
    fn redaction_covers_structured_and_spaced_credentials() {
        for input in [
            r#"{"api_key":"sk-synthetic-review-secret"}"#,
            "token= synthetic-review-secret",
            "api_key: synthetic-review-secret",
            r#"{"nested":[{"TOKEN":"synthetic-review-secret"}]}"#,
            "Authorization: Bearer synthetic-review-secret",
            "中文 secret = 'synthetic-review-secret' 保留说明",
            r#"credential (sk-synthetic-review-secret), end"#,
            r#"api_key: "synthetic-review-secret"#,
        ] {
            let output = sanitize_diagnostic_note(input);
            assert!(
                !output.contains("synthetic-review-secret"),
                "unredacted input: {input}"
            );
            assert!(output.contains("[REDACTED]"));
            assert_eq!(sanitize_diagnostic_note(&output), output);
        }
        assert_eq!(
            sanitize_diagnostic_note("普通说明\n保留 空白"),
            "普通说明\n保留 空白"
        );
    }
}
