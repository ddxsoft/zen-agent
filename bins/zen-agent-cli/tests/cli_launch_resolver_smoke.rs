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

#[test]
fn input_driven_modes_require_their_declared_input_shape() {
    let piped = TerminalFacts {
        stdin_is_terminal: false,
        stdout_is_terminal: false,
        stdin_has_consumable_input: true,
    };
    let empty_pipe = TerminalFacts::non_terminal();

    assert_eq!(
        resolve_launch(
            LaunchFacts::from_terminal(LaunchIntent::Ask, None, piped),
            DefaultUiPolicy::Legacy,
        ),
        Ok(LaunchTarget::OneShot)
    );
    assert_eq!(
        resolve_launch(
            LaunchFacts::from_terminal(LaunchIntent::EachLine, None, piped),
            DefaultUiPolicy::Legacy,
        ),
        Ok(LaunchTarget::Batch)
    );
    assert_eq!(
        resolve_launch(
            LaunchFacts::from_terminal_with_message(LaunchIntent::Ask, None, empty_pipe, true),
            DefaultUiPolicy::Legacy,
        ),
        Ok(LaunchTarget::OneShot)
    );
    assert_eq!(
        resolve_launch(
            LaunchFacts::from_terminal(LaunchIntent::Ask, None, empty_pipe),
            DefaultUiPolicy::Legacy,
        )
        .unwrap_err()
        .code,
        "INPUT_REQUIRED"
    );
    assert_eq!(
        resolve_launch(
            LaunchFacts::from_terminal(LaunchIntent::EachLine, None, empty_pipe),
            DefaultUiPolicy::Legacy,
        )
        .unwrap_err()
        .code,
        "EACH_LINE_REQUIRES_PIPE"
    );
}

#[test]
fn root_and_interactive_chat_require_both_terminals_under_each_policy() {
    for intent in [LaunchIntent::Root, LaunchIntent::ChatInteractive] {
        for policy in [DefaultUiPolicy::Legacy, DefaultUiPolicy::Next] {
            for terminal in [
                TerminalFacts {
                    stdin_is_terminal: true,
                    stdout_is_terminal: false,
                    stdin_has_consumable_input: false,
                },
                TerminalFacts::non_terminal(),
            ] {
                assert_eq!(
                    resolve_launch(LaunchFacts::from_terminal(intent, None, terminal), policy)
                        .unwrap_err()
                        .code,
                    "TERMINAL_REQUIRED"
                );
            }
        }
    }
}

#[test]
fn other_commands_dispatch_without_tty() {
    assert_eq!(
        resolve_launch(
            LaunchFacts::from_terminal_with_message(
                LaunchIntent::ChatMessage,
                None,
                TerminalFacts::non_terminal(),
                true,
            ),
            DefaultUiPolicy::Next,
        ),
        Ok(LaunchTarget::OneShot)
    );
    assert_eq!(
        resolve_launch(
            LaunchFacts::from_terminal(LaunchIntent::Other, None, TerminalFacts::non_terminal()),
            DefaultUiPolicy::Next,
        ),
        Ok(LaunchTarget::Dispatch)
    );
}

#[test]
fn plain_repl_requires_terminal_stdin_but_allows_redirected_stdout() {
    for stdout_is_terminal in [true, false] {
        let terminal = TerminalFacts {
            stdin_is_terminal: true,
            stdout_is_terminal,
            stdin_has_consumable_input: false,
        };
        assert_eq!(
            resolve_launch(
                LaunchFacts::from_terminal(LaunchIntent::ChatPlain, None, terminal),
                DefaultUiPolicy::Legacy,
            ),
            Ok(LaunchTarget::PlainRepl)
        );
    }
    assert_eq!(
        resolve_launch(
            LaunchFacts::from_terminal(
                LaunchIntent::ChatPlain,
                None,
                TerminalFacts::non_terminal(),
            ),
            DefaultUiPolicy::Legacy,
        )
        .unwrap_err()
        .code,
        "TERMINAL_REQUIRED"
    );
}
