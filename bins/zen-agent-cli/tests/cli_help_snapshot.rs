#[path = "support/removal.rs"]
#[allow(dead_code)]
mod removal;

use clap::{CommandFactory, Parser};
use zen_agent_cli::args::Cli;

const CANONICAL_ROOT: &[&str] = &[
    "chat",
    "ask",
    "session",
    "task",
    "skill",
    "mcp",
    "channel",
    "knowledge",
    "scheduler",
    "ops",
    "config",
    "call",
    "completions",
    "help",
];

#[test]
fn root_help_exposes_only_the_canonical_surface() {
    let mut root = Cli::command();
    root.build();
    let mut visible = root
        .get_subcommands()
        .filter(|command| !command.is_hide_set())
        .map(|command| (command.get_display_order(), command.get_name()))
        .collect::<Vec<_>>();
    visible.sort_by_key(|(display_order, _)| *display_order);
    assert_eq!(
        visible
            .into_iter()
            .map(|(_, name)| name)
            .collect::<Vec<_>>(),
        CANONICAL_ROOT
    );
}

#[test]
fn removed_root_paths_are_absent_from_parser_and_help() {
    for case in removal::cases() {
        let error =
            Cli::try_parse_from(&case.removed_argv).expect_err("removed root must not parse");
        assert!(matches!(
            error.kind(),
            clap::error::ErrorKind::InvalidSubcommand
                | clap::error::ErrorKind::UnknownArgument
                | clap::error::ErrorKind::MissingSubcommand
        ));
    }
    let help = run_help("");
    let canonical = CANONICAL_ROOT
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    for removed in removal::cases()
        .into_iter()
        .filter_map(|case| case.removed_argv.get(1).cloned())
        .filter(|name| !canonical.contains(name.as_str()))
        .collect::<std::collections::BTreeSet<_>>()
    {
        assert!(!help
            .lines()
            .any(|line| line.trim_start().starts_with(&removed)));
    }
}

#[test]
fn malformed_canonical_paths_stop_at_clap() {
    for argv in [
        vec!["zen", "ops"],
        vec!["zen", "ops", "approval"],
        vec!["zen", "config"],
        vec!["zen", "config", "provider"],
    ] {
        Cli::try_parse_from(argv).expect_err("missing canonical action must be rejected");
    }
}

fn run_help(path: &str) -> String {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_zen"));
    command.args(path.split_whitespace()).arg("--help");
    let output = command.output().expect("run canonical help");
    assert_eq!(output.status.code(), Some(0), "help failed for {path}");
    assert!(output.stderr.is_empty(), "help wrote stderr for {path}");
    String::from_utf8(output.stdout).expect("help must be UTF-8")
}

#[test]
fn ask_help_matches_approved_snapshot() {
    assert_eq!(
        run_help("ask"),
        include_str!("fixtures/cli_v0_20_3/ask_help.stdout"),
    );
}

#[test]
fn root_and_domain_help_match_approved_snapshots() {
    let snapshots = [
        ("", include_str!("fixtures/cli_v0_18_4/root_help.stdout")),
        (
            "chat",
            include_str!("fixtures/cli_v0_18_4/chat_help.stdout"),
        ),
        (
            "session",
            include_str!("fixtures/cli_v0_18_4/session_help.stdout"),
        ),
        (
            "task",
            include_str!("fixtures/cli_v0_18_4/task_help.stdout"),
        ),
        (
            "skill",
            include_str!("fixtures/cli_v0_18_4/skill_help.stdout"),
        ),
        ("mcp", include_str!("fixtures/cli_v0_18_4/mcp_help.stdout")),
        (
            "channel",
            include_str!("fixtures/cli_v0_18_4/channel_help.stdout"),
        ),
        (
            "knowledge",
            include_str!("fixtures/cli_v0_18_4/knowledge_help.stdout"),
        ),
        (
            "scheduler",
            include_str!("fixtures/cli_v0_18_4/scheduler_help.stdout"),
        ),
        ("ops", include_str!("fixtures/cli_v0_18_4/ops_help.stdout")),
        (
            "config",
            include_str!("fixtures/cli_v0_18_4/config_help.stdout"),
        ),
        (
            "call",
            include_str!("fixtures/cli_v0_18_4/call_help.stdout"),
        ),
        (
            "completions",
            include_str!("fixtures/cli_v0_18_4/completions_help.stdout"),
        ),
    ];

    for (path, expected) in snapshots {
        assert_eq!(run_help(path), expected, "help snapshot drifted for {path}");
    }
}

#[test]
fn canonical_action_help_matrix_is_non_empty_and_usage_classified() {
    let actions = include_str!("fixtures/cli_v0_18_4/actions_help.stdout")
        .lines()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    assert!(actions.len() >= 40, "action help matrix unexpectedly small");
    for action in actions {
        let help = run_help(action);
        assert!(help.contains("Usage:"), "missing Usage for {action}");
        assert!(help.contains(action), "help lost canonical path {action}");
    }
}

#[test]
#[ignore = "set ZEN_UPDATE_FIXTURES=1 to refresh v0.18.4 help snapshots"]
fn capture_v0_18_4_help_snapshots() {
    assert_eq!(std::env::var("ZEN_UPDATE_FIXTURES").as_deref(), Ok("1"));
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli_v0_18_4");
    std::fs::create_dir_all(&root).expect("create v0.18.4 fixture directory");
    for (path, file) in [
        ("", "root_help.stdout"),
        ("chat", "chat_help.stdout"),
        ("ask", "ask_help.stdout"),
        ("session", "session_help.stdout"),
        ("task", "task_help.stdout"),
        ("skill", "skill_help.stdout"),
        ("mcp", "mcp_help.stdout"),
        ("channel", "channel_help.stdout"),
        ("knowledge", "knowledge_help.stdout"),
        ("scheduler", "scheduler_help.stdout"),
        ("ops", "ops_help.stdout"),
        ("config", "config_help.stdout"),
        ("call", "call_help.stdout"),
        ("completions", "completions_help.stdout"),
    ] {
        std::fs::write(root.join(file), run_help(path)).expect("write help fixture");
    }
    std::fs::write(
        root.join("actions_help.stdout"),
        include_str!("fixtures/cli_v0_18_3/actions_help.stdout"),
    )
    .expect("write canonical action inventory");
}
