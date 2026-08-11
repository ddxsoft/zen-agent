use clap::{error::ErrorKind, Parser};
use zen_agent_cli::args::Cli;

#[test]
fn removed_ui_forms_are_unknown_arguments() {
    for argv in [
        vec!["zen", "--ui", "legacy"],
        vec!["zen", "chat", "--ui", "legacy"],
    ] {
        let error = Cli::try_parse_from(&argv).expect_err("removed UI flag must fail");
        assert_eq!(error.kind(), ErrorKind::UnknownArgument, "argv={argv:?}");
        assert_eq!(error.exit_code(), 2, "argv={argv:?}");
    }
}

#[test]
fn production_sources_have_no_ui_policy_or_dual_tui_symbols() {
    let source = [
        include_str!("../src/args/mod.rs"),
        include_str!("../src/launch/resolver.rs"),
        include_str!("../src/dispatch/mod.rs"),
        include_str!("../src/entry.rs"),
        include_str!("../src/bin/zen.rs"),
    ]
    .join("\n");
    assert!(source.contains("LaunchTarget::Tui"));
    for forbidden in [
        "DefaultUiPolicy",
        "ExplicitUi",
        "LegacyTui",
        "NextTui",
        "run_with_policy",
        "run_cli_typed_with_policy",
    ] {
        assert!(
            !source.contains(forbidden),
            "policy symbol remains: {forbidden}"
        );
    }
}
