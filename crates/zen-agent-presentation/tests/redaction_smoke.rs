use zen_agent_presentation::{
    bound_tool_result_text, redact_conversation_text, redact_operator_text,
    restricted_omitted_marker, truncate_utf8_prefix, truncate_utf8_suffix, ProjectionWarning,
    RestrictedReasonCode, Sensitivity, TOOL_RESULT_HEAD_BYTES, TOOL_RESULT_MAX_BYTES,
};

#[test]
fn conversation_policy_preserves_field_discussion_and_ordinary_urls() {
    for text in [
        "How should password reset work?",
        "Configure api_key and secret fields.",
        "https://localhost:8080/path",
        "postgres://localhost:5432",
        "Unicode 密码 😀",
    ] {
        assert_eq!(redact_conversation_text(text), (text.into(), false));
    }
    assert_eq!(
        redact_operator_text("Explain password and api_key"),
        ("REDACTED".into(), true)
    );
}

#[test]
fn conversation_policy_masks_credential_values_and_is_idempotent() {
    for text in [
        "API_KEY = real-value",
        "password: 'real-value with spaces'",
        "secret=real-value&scope=read",
        r#"{"items":[{"Password":"real-value","note":"keep visible"}]}"#,
        "Authorization: BEARER real-value",
        "https://user:real-value@host/path",
        "sk-real-value",
        "ghp_real-value",
    ] {
        let (safe, changed) = redact_conversation_text(text);
        assert!(changed, "{text}");
        assert!(!safe.contains("real-value"), "{text}: {safe}");
        assert_eq!(
            redact_conversation_text(&safe),
            (safe.clone(), false),
            "{text}: {safe}"
        );
        if text.contains("keep visible") {
            assert!(safe.contains("keep visible"));
        }
    }
    let (safe, changed) = redact_conversation_text("ordinary\u{1b}[31m\u{7} text");
    assert!(changed);
    assert!(!safe.contains('\u{1b}') && !safe.contains('\u{7}'));
}

#[test]
fn utf8_prefix_truncation_never_splits_codepoint() {
    let input = "a😀b";
    let (kept, truncated) = truncate_utf8_prefix(input, 3);
    assert_eq!(kept, "a");
    assert!(truncated);
    assert!(std::str::from_utf8(kept.as_bytes()).is_ok());
}

#[test]
fn utf8_suffix_truncation_never_splits_codepoint() {
    let input = "a😀b";
    let (kept, truncated) = truncate_utf8_suffix(input, 3);
    assert_eq!(kept, "b");
    assert!(truncated);
    assert!(std::str::from_utf8(kept.as_bytes()).is_ok());
}

#[test]
fn tool_result_bound_keeps_head_marker_and_tail_budget() {
    let original_bytes = TOOL_RESULT_MAX_BYTES + 1024;
    let input = "x".repeat(original_bytes);
    let (out, truncated, reported) = bound_tool_result_text(&input);
    assert!(truncated);
    assert_eq!(reported, original_bytes);
    assert!(out.len() <= TOOL_RESULT_MAX_BYTES);
    assert!(out.contains("truncated original_bytes="));
    assert!(out.starts_with(&"x".repeat(TOOL_RESULT_HEAD_BYTES)));
    assert!(out.ends_with(&"x".repeat(1024)));
}

#[test]
fn tool_result_multibyte_head_and_tail_boundaries_remain_valid_utf8() {
    let input = format!(
        "{}😀middle😀{}",
        "h".repeat(TOOL_RESULT_HEAD_BYTES - 2),
        "tail".repeat(8 * 1024)
    );
    let (out, truncated, reported) = bound_tool_result_text(&input);
    assert!(truncated);
    assert_eq!(reported, input.len());
    assert!(out.len() <= TOOL_RESULT_MAX_BYTES);
    assert!(std::str::from_utf8(out.as_bytes()).is_ok());
    assert!(out.ends_with("tail"));
    assert!(out.contains("truncated original_bytes="));
}

#[test]
fn tool_result_exact_64kib_is_not_truncated() {
    let input = "a".repeat(TOOL_RESULT_MAX_BYTES);
    let (out, truncated, reported) = bound_tool_result_text(&input);
    assert!(!truncated);
    assert_eq!(reported, TOOL_RESULT_MAX_BYTES);
    assert_eq!(out, input);
}

#[test]
fn tool_result_one_under_and_one_over_boundaries() {
    let under = "b".repeat(TOOL_RESULT_MAX_BYTES - 1);
    let (out_under, truncated_under, reported_under) = bound_tool_result_text(&under);
    assert!(!truncated_under);
    assert_eq!(reported_under, TOOL_RESULT_MAX_BYTES - 1);
    assert_eq!(out_under, under);

    let over = "c".repeat(TOOL_RESULT_MAX_BYTES + 1);
    let (out_over, truncated_over, reported_over) = bound_tool_result_text(&over);
    assert!(truncated_over);
    assert_eq!(reported_over, TOOL_RESULT_MAX_BYTES + 1);
    assert!(out_over.len() <= TOOL_RESULT_MAX_BYTES);
}

fn unicode_fixture_around(limit: usize, delta: isize) -> String {
    let desired = limit.saturating_add_signed(delta);
    let mut input = "h".repeat(TOOL_RESULT_HEAD_BYTES - 2);
    input.push('😀');
    let tail_marker = "界tail";
    let fill = desired.saturating_sub(input.len() + tail_marker.len());
    input.push_str(&"m".repeat(fill));
    input.push_str(tail_marker);
    input
}

#[test]
fn tool_result_boundary_is_utf8_safe_at_head_marker_tail_edges() {
    for delta in -8_isize..=8 {
        let input = unicode_fixture_around(TOOL_RESULT_MAX_BYTES, delta);
        let (text, truncated, original_bytes) = bound_tool_result_text(&input);
        assert_eq!(original_bytes, input.len());
        assert!(text.len() <= TOOL_RESULT_MAX_BYTES);
        assert!(std::str::from_utf8(text.as_bytes()).is_ok());
        if input.len() > TOOL_RESULT_MAX_BYTES {
            assert!(truncated);
            assert!(text.contains(&format!("original_bytes={original_bytes}")));
        } else {
            assert!(!truncated);
            assert_eq!(text, input);
        }
    }
}

#[test]
fn restricted_omitted_marker_uses_only_typed_reason_codes() {
    let cases = [
        (
            RestrictedReasonCode::ProviderPayload,
            "[omitted:provider_payload]",
        ),
        (RestrictedReasonCode::Credential, "[omitted:credential]"),
        (
            RestrictedReasonCode::AbsolutePath,
            "[omitted:absolute_path]",
        ),
        (
            RestrictedReasonCode::ProviderError,
            "[omitted:provider_error]",
        ),
        (RestrictedReasonCode::Unspecified, "[omitted:unspecified]"),
    ];
    for (reason, expected) in cases {
        assert_eq!(restricted_omitted_marker(reason), expected);
    }

    let warning = ProjectionWarning::RestrictedOmitted {
        block_kind: "Diagnostics",
    };
    assert!(format!("{warning:?}").contains("RestrictedOmitted"));
    let _ = Sensitivity::RestrictedOmitted;
}
