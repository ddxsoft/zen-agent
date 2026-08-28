#[test]
fn utf8_byte_upper_bound_never_underestimates_char_fallback() {
    for text in [
        "",
        "ascii",
        "太乙玄学",
        "🙂🙂🙂",
        "a太🙂z",
        "e\u{301}",
        "\0binary-like",
    ] {
        assert!(
            zen_agent_app::upper_bound_units_for_bytes_for_test(text.len())
                >= zen_agent_app::estimate_text_units_for_test(text),
            "upper bound underestimated {text:?}"
        );
    }
}

#[test]
fn utf8_byte_upper_bound_saturates_without_panicking() {
    let bound = zen_agent_app::upper_bound_units_for_bytes_for_test(usize::MAX);
    assert_eq!(bound, u32::MAX.saturating_add(3) / 4);
}
