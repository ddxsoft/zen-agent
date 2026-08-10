use clap::Parser;
use zen_agent_cli::args::{Cli, Command};

#[test]
fn root_and_chat_accept_only_legacy_ui() {
    let root = Cli::try_parse_from(["zen", "--ui", "legacy"]).expect("root legacy parses");
    assert!(root.command.is_none());

    let chat = Cli::try_parse_from(["zen", "chat", "--ui", "legacy"]).expect("chat legacy parses");
    assert!(matches!(chat.command, Some(Command::Chat { .. })));

    assert!(Cli::try_parse_from(["zen", "--ui", "next"]).is_err());
    assert!(
        Cli::try_parse_from(["zen", "ask", "--session-id", "s", "m", "--ui", "legacy"]).is_err()
    );
}

#[test]
fn production_wrapper_is_hard_wired_to_next() {
    let source = include_str!("../src/dispatch/mod.rs");
    assert!(source.contains("run_cli_typed_with_policy(cli, input, DefaultUiPolicy::Next)"));
    for forbidden in ["std::env::var", "profile.default_ui", "hidden_next"] {
        assert!(!source.contains(forbidden));
    }
}

#[test]
fn next_policy_is_hard_wired_in_production_and_rehearsal() {
    let production = include_str!("../src/main.rs");
    let rehearsal = include_str!("../src/bin/zen_m3_next_rehearsal.rs");
    assert_eq!(production.matches("DefaultUiPolicy::Next").count(), 1);
    assert_eq!(rehearsal.matches("DefaultUiPolicy::Next").count(), 1);
    for forbidden in ["std::env::var", "--ui-next", "profile_dir.join"] {
        assert!(!rehearsal.contains(forbidden));
    }
}
