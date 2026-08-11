#[test]
fn production_wrapper_uses_the_single_entry_and_runtime() {
    let main = include_str!("../src/bin/zen.rs");
    let entry = include_str!("../src/entry.rs");
    let dispatch = include_str!("../src/dispatch/mod.rs");
    let resolver = include_str!("../src/launch/resolver.rs");
    let production_sources = format!("{main}\n{entry}\n{dispatch}\n{resolver}");

    assert!(main.contains("zen_agent_cli::entry::run()"));
    assert!(entry.contains("pub fn run() -> std::process::ExitCode"));
    assert!(entry.contains("fn execute() -> u8"));
    assert!(dispatch.contains("crate::launch::resolve_launch(launch_facts)"));
    assert!(resolver.contains("Ok(LaunchTarget::Tui)"));

    for forbidden in [
        "DefaultUiPolicy",
        "ExplicitUi",
        "LegacyTui",
        "NextTui",
        "std::env::var",
        "profile.default_ui",
        "hidden_next",
        "--ui-next",
    ] {
        assert!(
            !production_sources.contains(forbidden),
            "production launch contains {forbidden}"
        );
    }
}
