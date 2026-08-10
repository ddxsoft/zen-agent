use clap::Parser;
use zen_agent_cli::args::Cli;
use zen_agent_cli::output::{color_enabled, resolve_output_mode, ColorMode, OutputMode};

fn parse(args: &[&str]) -> Cli {
    Cli::try_parse_from(args).unwrap_or_else(|error| panic!("parse {args:?}: {error}"))
}

#[test]
fn global_output_and_color_modes_parse_with_stable_defaults() {
    let defaults = parse(&["zen", "ops", "status"]);
    assert_eq!(defaults.output, None);
    assert_eq!(defaults.color, ColorMode::Auto);

    for (name, expected) in [
        ("human", OutputMode::Human),
        ("plain", OutputMode::Plain),
        ("json", OutputMode::Json),
        ("jsonl", OutputMode::Jsonl),
        ("quiet", OutputMode::Quiet),
    ] {
        let cli = parse(&["zen", "--output", name, "ops", "status"]);
        assert_eq!(cli.output, Some(expected));
    }

    for (name, expected) in [
        ("auto", ColorMode::Auto),
        ("always", ColorMode::Always),
        ("never", ColorMode::Never),
    ] {
        let cli = parse(&["zen", "ops", "status", "--color", name]);
        assert_eq!(cli.color, expected);
    }
}

#[test]
fn json_alias_resolves_and_rejects_non_json_conflicts() {
    assert_eq!(resolve_output_mode(None, false).unwrap(), OutputMode::Human);
    assert_eq!(resolve_output_mode(None, true).unwrap(), OutputMode::Json);
    assert_eq!(
        resolve_output_mode(Some(OutputMode::Json), true).unwrap(),
        OutputMode::Json
    );
    let error = resolve_output_mode(Some(OutputMode::Plain), true).unwrap_err();
    assert_eq!(error.code, "OUTPUT_MODE_CONFLICT");
    assert_eq!(error.exit_code(), 2);

    let before = parse(&["zen", "--json", "ops", "status"]);
    assert!(before.json);
    let after = parse(&["zen", "ops", "status", "--json"]);
    assert!(after.json);
}

#[test]
fn structured_and_plain_modes_never_enable_color() {
    for output in [
        OutputMode::Plain,
        OutputMode::Json,
        OutputMode::Jsonl,
        OutputMode::Quiet,
    ] {
        assert!(!color_enabled(output, ColorMode::Always, true));
    }
    assert!(color_enabled(OutputMode::Human, ColorMode::Always, false));
    assert!(color_enabled(OutputMode::Human, ColorMode::Auto, true));
    assert!(!color_enabled(OutputMode::Human, ColorMode::Auto, false));
    assert!(!color_enabled(OutputMode::Human, ColorMode::Never, true));
}

#[tokio::test]
async fn command_context_preserves_resolved_modes_without_connecting() {
    let context = zen_agent_cli::dispatch::CommandContext::from_endpoint_with_modes(
        "http://127.0.0.1:1",
        OutputMode::Jsonl,
        ColorMode::Never,
    )
    .expect("lazy context");
    assert_eq!(context.output, OutputMode::Jsonl);
    assert_eq!(context.color, ColorMode::Never);
}
