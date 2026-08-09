use zen_agent_tui_app::theme::{ColorDepth, Theme, ThemeId, ThemeRole};

#[test]
fn no_color_theme_has_no_foreground_or_background_but_roles_remain_distinct_ids() {
    let theme = Theme::default_dark();
    for role in ThemeRole::ALL {
        let style = theme.style(role, ColorDepth::NoColor);
        assert_eq!(style.fg, None, "{role:?}");
        assert_eq!(style.bg, None, "{role:?}");
    }
    assert_ne!(ThemeRole::Approval, ThemeRole::Error);
    assert_eq!(theme.id(), ThemeId(1));
}

#[test]
fn color_depth_cache_codes_are_closed_and_round_trip() {
    for depth in [
        ColorDepth::NoColor,
        ColorDepth::Ansi16,
        ColorDepth::Ansi256,
        ColorDepth::TrueColor,
    ] {
        assert_eq!(ColorDepth::from_cache_code(depth.cache_code()), Some(depth));
    }
    assert_eq!(ColorDepth::from_cache_code(4), None);
    assert_eq!(ColorDepth::from_cache_code(u8::MAX), None);
}
