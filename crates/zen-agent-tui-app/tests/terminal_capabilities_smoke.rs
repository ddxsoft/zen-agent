use zen_agent_tui_app::terminal::{detect_terminal_capabilities_from, BorderSet, CapabilityInputs};
use zen_agent_tui_app::theme::ColorDepth;

#[test]
fn non_tty_uses_ascii_fallback() {
    let capabilities = detect_terminal_capabilities_from(CapabilityInputs {
        stdout_is_terminal: false,
        term: Some("xterm-256color".to_owned()),
        colorterm: Some("truecolor".to_owned()),
        no_color: false,
    });
    assert!(!capabilities.stdout_is_terminal);
    assert!(!capabilities.unicode);
    assert_eq!(capabilities.border_set, BorderSet::Ascii);
    assert_eq!(capabilities.color_depth, ColorDepth::NoColor);
}

#[test]
fn dumb_terminal_uses_ascii_fallback() {
    let capabilities = detect_terminal_capabilities_from(CapabilityInputs {
        stdout_is_terminal: true,
        term: Some("dumb".to_owned()),
        colorterm: Some("truecolor".to_owned()),
        no_color: false,
    });
    assert!(!capabilities.unicode);
    assert_eq!(capabilities.border_set, BorderSet::Ascii);
    assert_eq!(capabilities.color_depth, ColorDepth::NoColor);
}

#[test]
fn interactive_non_dumb_terminal_uses_unicode() {
    let capabilities = detect_terminal_capabilities_from(CapabilityInputs {
        stdout_is_terminal: true,
        term: Some("xterm-256color".to_owned()),
        colorterm: None,
        no_color: false,
    });
    assert!(capabilities.unicode);
    assert_eq!(capabilities.border_set, BorderSet::Unicode);
    assert_eq!(capabilities.color_depth, ColorDepth::Ansi256);
}

#[test]
fn no_color_wins_over_truecolor_and_preserves_ascii_independently() {
    let capabilities = detect_terminal_capabilities_from(CapabilityInputs {
        stdout_is_terminal: true,
        term: Some("xterm-256color".to_owned()),
        colorterm: Some("truecolor".to_owned()),
        no_color: true,
    });
    assert_eq!(capabilities.color_depth, ColorDepth::NoColor);
    assert!(capabilities.unicode);
    assert_eq!(capabilities.border_set, BorderSet::Unicode);
}

#[test]
fn color_depth_detection_is_closed_and_deterministic() {
    let cases = [
        (
            Some("truecolor"),
            Some("xterm-256color"),
            ColorDepth::TrueColor,
        ),
        (None, Some("xterm-256color"), ColorDepth::Ansi256),
        (None, Some("xterm"), ColorDepth::Ansi16),
        (None, Some("dumb"), ColorDepth::NoColor),
    ];
    for (colorterm, term, expected) in cases {
        let capabilities = detect_terminal_capabilities_from(CapabilityInputs {
            stdout_is_terminal: true,
            term: term.map(str::to_owned),
            colorterm: colorterm.map(str::to_owned),
            no_color: false,
        });
        assert_eq!(capabilities.color_depth, expected);
    }
}
