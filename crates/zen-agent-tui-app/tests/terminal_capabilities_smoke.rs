use zen_agent_tui_app::terminal::{detect_terminal_capabilities_from, BorderSet, CapabilityInputs};

#[test]
fn non_tty_uses_ascii_fallback() {
    let capabilities = detect_terminal_capabilities_from(CapabilityInputs {
        stdout_is_terminal: false,
        term: Some("xterm-256color".to_owned()),
    });
    assert!(!capabilities.stdout_is_terminal);
    assert!(!capabilities.unicode);
    assert_eq!(capabilities.border_set, BorderSet::Ascii);
}

#[test]
fn dumb_terminal_uses_ascii_fallback() {
    let capabilities = detect_terminal_capabilities_from(CapabilityInputs {
        stdout_is_terminal: true,
        term: Some("dumb".to_owned()),
    });
    assert!(!capabilities.unicode);
    assert_eq!(capabilities.border_set, BorderSet::Ascii);
}

#[test]
fn interactive_non_dumb_terminal_uses_unicode() {
    let capabilities = detect_terminal_capabilities_from(CapabilityInputs {
        stdout_is_terminal: true,
        term: Some("xterm-256color".to_owned()),
    });
    assert!(capabilities.unicode);
    assert_eq!(capabilities.border_set, BorderSet::Unicode);
}
