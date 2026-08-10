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
