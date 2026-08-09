use ratatui::style::Color;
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

#[test]
fn code_roles_use_the_frozen_project_palette() {
    let theme = Theme::default_dark();
    let cases = [
        (
            ThemeRole::Code,
            Color::Rgb(0xc9, 0xd1, 0xd9),
            Color::Indexed(252),
            Color::Gray,
        ),
        (
            ThemeRole::CodeKeyword,
            Color::Rgb(0xff, 0x7b, 0x72),
            Color::Indexed(210),
            Color::Red,
        ),
        (
            ThemeRole::CodeString,
            Color::Rgb(0xa5, 0xd6, 0xff),
            Color::Indexed(153),
            Color::Cyan,
        ),
        (
            ThemeRole::CodeComment,
            Color::Rgb(0x8b, 0x94, 0x9e),
            Color::Indexed(245),
            Color::DarkGray,
        ),
    ];
    for (role, true_color, ansi256, ansi16) in cases {
        assert_eq!(
            theme.style(role, ColorDepth::TrueColor).fg,
            Some(true_color)
        );
        assert_eq!(theme.style(role, ColorDepth::Ansi256).fg, Some(ansi256));
        assert_eq!(theme.style(role, ColorDepth::Ansi16).fg, Some(ansi16));
        assert_eq!(theme.style(role, ColorDepth::NoColor).fg, None);
    }
    assert_eq!(ThemeRole::ALL.len(), 25);
}
