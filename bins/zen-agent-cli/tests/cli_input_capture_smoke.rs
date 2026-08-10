//! M4 Task 2: root-owned invocation input capture.

use std::path::PathBuf;

use clap::Parser;
use zen_agent_cli::{
    args::Cli,
    input::{should_capture_piped_stdin, InvocationInput},
    launch::TerminalFacts,
};

fn read(path: &str) -> String {
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
    std::fs::read_to_string(&full).unwrap_or_else(|err| panic!("read {}: {err}", full.display()))
}

#[test]
fn input_module_owns_invocation_input_contract() {
    let source = read("src/input.rs");
    for symbol in [
        "pub struct InvocationInput",
        "pub fn capture(cli: &crate::args::Cli)",
        "pub const fn for_test",
        "pub fn should_capture_piped_stdin",
        "STDIN_TOO_LARGE",
    ] {
        assert!(source.contains(symbol), "input.rs missing `{symbol}`");
    }
}

#[test]
fn entry_captures_invocation_input_once() {
    let entry = read("src/entry.rs");
    assert!(entry.contains("InvocationInput::capture(&cli)"));
    assert!(!entry.contains("stdin_has_consumable_input: false"));
}

fn parse(args: &[&str]) -> Cli {
    Cli::try_parse_from(args).expect("CLI arguments should parse")
}

#[test]
fn piped_stdin_capture_is_limited_to_message_less_ask() {
    let non_terminal = TerminalFacts::non_terminal();
    let both_terminal = TerminalFacts::both_terminal();

    assert!(!should_capture_piped_stdin(&parse(&["zen"]), non_terminal));
    assert!(!should_capture_piped_stdin(
        &parse(&["zen", "chat"]),
        non_terminal
    ));
    assert!(!should_capture_piped_stdin(
        &parse(&["zen", "chat", "--plain"]),
        non_terminal
    ));
    assert!(!should_capture_piped_stdin(
        &parse(&["zen", "ask", "-m", "hello"]),
        non_terminal
    ));
    assert!(should_capture_piped_stdin(
        &parse(&["zen", "ask"]),
        non_terminal
    ));
    assert!(!should_capture_piped_stdin(
        &parse(&["zen", "ask"]),
        both_terminal
    ));
}

#[test]
fn for_test_derives_consumable_input_from_payload_presence() {
    let without_payload = InvocationInput::for_test(TerminalFacts::non_terminal(), None);
    assert!(!without_payload.terminal.stdin_has_consumable_input);
    let empty_payload =
        InvocationInput::for_test(TerminalFacts::non_terminal(), Some(String::new()));
    assert!(!empty_payload.terminal.stdin_has_consumable_input);

    let with_payload =
        InvocationInput::for_test(TerminalFacts::non_terminal(), Some("payload\n".to_owned()));
    assert!(with_payload.terminal.stdin_has_consumable_input);
    assert_eq!(with_payload.piped_stdin.as_deref(), Some("payload\n"));
}
