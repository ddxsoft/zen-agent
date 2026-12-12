use clap::Parser;
use zen_agent_cli::args::Cli;

fn parsed_debug(argv: &[&str]) -> String {
    let cli = Cli::try_parse_from(argv)
        .unwrap_or_else(|error| panic!("expected {argv:?} to parse, got: {error}"));
    format!("{:?}", cli.command)
}

#[test]
fn canonical_ask_accepts_explicit_positional_and_pipe_modes() {
    let explicit = parsed_debug(&["zen", "ask", "-m", "hello"]);
    assert!(explicit.contains("session_id: None"));
    assert!(explicit.contains("message: Some(\"hello\")"));
    assert!(explicit.contains("positional_message: None"));
    assert!(explicit.contains("each_line: false"));

    let positional = parsed_debug(&["zen", "ask", "hello positional"]);
    assert!(positional.contains("session_id: None"));
    assert!(positional.contains("message: None"));
    assert!(positional.contains("positional_message: Some(\"hello positional\")"));
    assert!(positional.contains("each_line: false"));

    let batch = parsed_debug(&["zen", "ask", "--each-line"]);
    assert!(batch.contains("session_id: None"));
    assert!(batch.contains("each_line: true"));

    let session_batch = parsed_debug(&["zen", "ask", "--session-id", "session-1", "--each-line"]);
    assert!(session_batch.contains("session_id: Some(\"session-1\")"));
    assert!(session_batch.contains("each_line: true"));
}

#[test]
fn canonical_chat_accepts_explicit_plain_mode() {
    let plain = parsed_debug(&["zen", "chat", "--plain"]);
    assert!(plain.contains("session_id: None"));
    assert!(plain.contains("plain: true"));

    let session_plain = parsed_debug(&["zen", "chat", "--session-id", "session-1", "--plain"]);
    assert!(session_plain.contains("session_id: Some(\"session-1\")"));
    assert!(session_plain.contains("plain: true"));
}

#[test]
fn message_pipe_and_plain_conflicts_fail_at_parse_time() {
    for argv in [
        vec!["zen", "ask", "-m", "one", "two"],
        vec!["zen", "ask", "-m", "one", "--each-line"],
        vec!["zen", "ask", "--each-line", "--stream"],
        vec!["zen", "chat", "-m", "one", "--plain"],
    ] {
        assert!(
            Cli::try_parse_from(&argv).is_err(),
            "expected {argv:?} to be rejected"
        );
    }
}

#[test]
fn dispatcher_builds_each_launch_intent_once() {
    let source = include_str!("../src/dispatch/mod.rs");
    assert!(source.contains("fn launch_facts("));
    assert!(source.contains("cli: &Cli"));
    assert!(source.contains("input: &InvocationInput"));
    assert!(source.contains("if args.each_line"));
    assert!(source.contains("LaunchIntent::EachLine"));
    assert!(source.contains("if *plain"));
    assert!(source.contains("LaunchIntent::ChatPlain"));
}

#[test]
fn parallel_research_requires_streaming_and_excludes_explicit_preset() {
    assert!(Cli::try_parse_from(["zen", "ask", "--stream", "--parallel-research", "question"]).is_ok());
    assert!(Cli::try_parse_from(["zen", "ask", "--parallel-research", "question"]).is_err());
    assert!(Cli::try_parse_from([
        "zen", "ask", "--stream", "--parallel-research", "--subagent-preset", "readonly", "question",
    ]).is_err());
    assert!(Cli::try_parse_from([
        "zen", "ask", "--stream", "--subagent-preset", "readonly", "question",
    ]).is_ok());
}