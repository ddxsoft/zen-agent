#[derive(serde::Deserialize)]
struct RemovalCase {
    removed_argv: Vec<String>,
    canonical_argv: Vec<String>,
    canonical_path: String,
}

fn cases() -> Vec<RemovalCase> {
    serde_json::from_str(include_str!("fixtures/cli_v0_18_4/removed_roots.json"))
        .expect("valid v0.18.4 removal fixture")
}

#[test]
fn all_46_removed_invocations_are_usage_errors_without_stdout_or_warning() {
    let cases = cases();
    assert_eq!(cases.len(), 46);
    for case in cases {
        for structured in [false, true] {
            let mut args = case
                .removed_argv
                .iter()
                .skip(1)
                .cloned()
                .collect::<Vec<_>>();
            if structured {
                args.splice(0..0, ["--output".to_owned(), "json".to_owned()]);
            }
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
                .args(args)
                .output()
                .expect("run removed invocation");
            assert_eq!(output.status.code(), Some(2), "{}", case.canonical_path);
            assert!(
                output.stdout.is_empty(),
                "{} polluted stdout",
                case.canonical_path
            );
            let stderr = String::from_utf8(output.stderr).expect("stderr UTF-8");
            assert!(!stderr.contains("ZEN0183_DEPRECATED_COMMAND"));
            assert!(
                stderr.contains("Usage:"),
                "{} lacks usage",
                case.canonical_path
            );
        }
    }
}

use clap::Parser;
use zen_agent_cli::args::Cli;

#[test]
fn every_replacement_still_parses() {
    for case in cases() {
        let cli = Cli::try_parse_from(&case.canonical_argv)
            .unwrap_or_else(|error| panic!("{}: {error}", case.canonical_path));
        assert!(cli.command.is_some(), "{}", case.canonical_path);
    }
}

#[test]
fn all_13_canonical_roots_still_parse() {
    let cases: [&[&str]; 13] = [
        &["zen", "chat", "--message", "hello"],
        &["zen", "ask", "hello"],
        &["zen", "session", "create"],
        &["zen", "task", "list"],
        &["zen", "skill", "extensions"],
        &["zen", "mcp", "list"],
        &["zen", "channel", "list"],
        &["zen", "knowledge", "list"],
        &["zen", "scheduler", "status"],
        &["zen", "ops", "compatibility"],
        &["zen", "config", "models"],
        &["zen", "call", "--method", "health"],
        &["zen", "completions", "bash"],
    ];
    for argv in cases {
        assert!(Cli::try_parse_from(argv).is_ok(), "{}", argv.join(" "));
    }
}
