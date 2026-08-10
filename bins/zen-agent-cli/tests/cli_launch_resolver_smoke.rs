use zen_agent_cli::launch::{
    resolve_launch, DefaultUiPolicy, ExplicitUi, LaunchFacts, LaunchIntent, LaunchTarget,
    TerminalFacts,
};

#[test]
fn omitted_ui_obeys_only_the_injected_policy() {
    let tty_root = LaunchFacts::root(TerminalFacts::both_terminal());
    assert_eq!(
        resolve_launch(tty_root, DefaultUiPolicy::Legacy),
        Ok(LaunchTarget::LegacyTui)
    );
    assert_eq!(
        resolve_launch(tty_root, DefaultUiPolicy::Next),
        Ok(LaunchTarget::NextTui)
    );
}

#[test]
fn explicit_legacy_wins_under_both_policies() {
    for policy in [DefaultUiPolicy::Legacy, DefaultUiPolicy::Next] {
        assert_eq!(
            resolve_launch(
                LaunchFacts::chat_legacy(TerminalFacts::both_terminal()),
                policy
            ),
            Ok(LaunchTarget::LegacyTui)
        );
    }
}

#[test]
fn invalid_legacy_combinations_are_usage_errors() {
    for intent in [
        LaunchIntent::Ask,
        LaunchIntent::ChatMessage,
        LaunchIntent::ChatPlain,
        LaunchIntent::EachLine,
    ] {
        let facts = LaunchFacts {
            intent,
            explicit_ui: Some(ExplicitUi::Legacy),
            ..LaunchFacts::non_tty()
        };
        assert_eq!(
            resolve_launch(facts, DefaultUiPolicy::Legacy)
                .unwrap_err()
                .exit_code(),
            2
        );
    }
}
