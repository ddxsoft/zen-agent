use zen_agent_tui::TuiTarget;

#[test]
fn both_targets_are_public_and_selected_in_process() {
    assert_eq!(TuiTarget::Legacy.as_str(), "legacy");
    assert_eq!(TuiTarget::Next.as_str(), "next");
}

#[test]
fn binary_main_delegates_to_library_launch_once() {
    let source = include_str!("../src/main.rs");
    assert_eq!(source.matches("zen_agent_tui::launch(").count(), 1);
    for forbidden in [
        "std::process::Command",
        "tokio::runtime::Runtime::new",
        "Command::new(",
    ] {
        assert!(
            !source.contains(forbidden),
            "shim boundary contains {forbidden}"
        );
    }
}

#[test]
fn shim_warning_is_static_and_mentions_v0184() {
    let source = include_str!("../src/main.rs");
    assert!(source.contains("ZEN0183_DEPRECATED_COMMAND"));
    assert!(source.contains("use `zen --ui legacy`"));
    assert!(source.contains("removal: v0.18.4"));
    for forbidden in [
        "std::process::Command",
        "Command::new(",
        "zen.exe",
        "zen-agent-tui.exe",
    ] {
        assert!(!source.contains(forbidden));
    }
}
