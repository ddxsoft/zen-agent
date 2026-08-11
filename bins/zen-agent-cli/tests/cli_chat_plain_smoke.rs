use zen_agent_cli::launch::{
    resolve_launch, DefaultUiPolicy, LaunchFacts, LaunchIntent, LaunchTarget, TerminalFacts,
};

#[test]
fn explicit_plain_is_independent_of_stdout_terminal_state() {
    for stdout_is_terminal in [true, false] {
        let terminal = TerminalFacts {
            stdin_is_terminal: true,
            stdout_is_terminal,
            stdin_has_consumable_input: false,
        };
        assert_eq!(
            resolve_launch(
                LaunchFacts::from_terminal(LaunchIntent::ChatPlain, None, terminal),
                DefaultUiPolicy::Next,
            ),
            Ok(LaunchTarget::PlainRepl)
        );
    }
}

#[test]
fn root_routes_plain_to_the_text_repl_facade() {
    let root = include_str!("../src/dispatch/mod.rs");
    let chat = include_str!("../src/dispatch/chat.rs");
    let repl = include_str!("../src/chat_repl.rs");
    assert!(root.contains("LaunchTarget::PlainRepl"));
    assert!(root.contains("chat::run_plain_repl"));
    assert!(chat.contains("pub(crate) async fn run_plain_repl"));
    assert!(chat.contains("chat_repl::run_plain_repl"));
    assert!(repl.contains("pub async fn run_plain_repl"));
}

#[test]
fn focused_plain_adapter_has_no_tui_subprocess_or_runtime_bootstrap() {
    let chat = include_str!("../src/dispatch/chat.rs");
    for forbidden in [
        "zen_agent_tui::launch",
        "launch_tui",
        "std::process::Command",
        "Builder::new_multi_thread",
        "Runtime::new",
    ] {
        assert!(
            !chat.contains(forbidden),
            "plain adapter contains {forbidden}"
        );
    }
}
