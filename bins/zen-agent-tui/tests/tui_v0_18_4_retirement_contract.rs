use std::path::Path;

#[test]
fn library_is_a_single_app_facade_and_legacy_runtime_is_absent() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let launch = std::fs::read_to_string(root.join("src/launch.rs")).expect("launch source");
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).expect("lib source");
    assert_eq!(launch.matches("zen_agent_tui_app::run_preview(").count(), 1);
    assert!(launch.contains("zen_agent_tui_app::PreviewEventMode"));
    for relative in [
        "src/main.rs",
        "src/dashboard",
        "src/ui.rs",
        "src/composer.rs",
        "src/client.rs",
        "src/presentation.rs",
        "src/tool_result_legacy.rs",
        "src/test_support",
    ] {
        assert!(
            !root.join(relative).exists(),
            "legacy path remains: {relative}"
        );
    }
    for forbidden in [
        "TuiTarget",
        "LegacyLaunchOptions",
        "LegacyView",
        "run_interactive_chat_terminal",
        "legacy_contract",
        "tool_result_legacy",
        "event::poll",
        "Terminal::new",
    ] {
        assert!(
            !format!("{lib}\n{launch}").contains(forbidden),
            "found {forbidden}"
        );
    }
}
