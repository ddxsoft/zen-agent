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
fn deprecated_root_paths_are_hidden_but_still_parse() {
    for argv in [
        vec!["zen", "status"],
        vec!["zen", "prompt", "session-1", "hello"],
        vec!["zen", "start-session"],
        vec!["zen", "inspect-session", "session-1"],
        vec!["zen", "tasks"],
        vec!["zen", "inspect-task", "task-1"],
        vec!["zen", "watch-task", "task-1"],
        vec!["zen", "doctor"],
    ] {
        Cli::try_parse_from(argv).expect("deprecated root path must remain parseable");
    }

    let mut root = Cli::command();
    root.build();
    for legacy in [
        "status",
        "prompt",
        "start-session",
        "inspect-session",
        "tasks",
        "inspect-task",
        "watch-task",
        "doctor",
    ] {
        let command = root
            .get_subcommands()
            .find(|command| command.get_name() == legacy)
            .unwrap_or_else(|| panic!("legacy parser entry disappeared: {legacy}"));
        assert!(
            command.is_hide_set(),
            "legacy entry is still visible: {legacy}"
        );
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
fn root_and_domain_help_match_v0_18_3_snapshots() {
    let snapshots = [
        ("", include_str!("fixtures/cli_v0_18_3/root_help.stdout")),
        (
            "chat",
            include_str!("fixtures/cli_v0_18_3/chat_help.stdout"),
        ),
        ("ask", include_str!("fixtures/cli_v0_18_3/ask_help.stdout")),
        (
            "session",
            include_str!("fixtures/cli_v0_18_3/session_help.stdout"),
        ),
        (
            "task",
            include_str!("fixtures/cli_v0_18_3/task_help.stdout"),
        ),
        (
            "skill",
            include_str!("fixtures/cli_v0_18_3/skill_help.stdout"),
        ),
        ("mcp", include_str!("fixtures/cli_v0_18_3/mcp_help.stdout")),
        (
            "channel",
            include_str!("fixtures/cli_v0_18_3/channel_help.stdout"),
        ),
        (
            "knowledge",
            include_str!("fixtures/cli_v0_18_3/knowledge_help.stdout"),
        ),
        (
            "scheduler",
            include_str!("fixtures/cli_v0_18_3/scheduler_help.stdout"),
        ),
        ("ops", include_str!("fixtures/cli_v0_18_3/ops_help.stdout")),
        (
            "config",
            include_str!("fixtures/cli_v0_18_3/config_help.stdout"),
        ),
        (
            "call",
            include_str!("fixtures/cli_v0_18_3/call_help.stdout"),
        ),
        (
            "completions",
            include_str!("fixtures/cli_v0_18_3/completions_help.stdout"),
        ),
    ];

    for (path, expected) in snapshots {
        assert_eq!(run_help(path), expected, "help snapshot drifted for {path}");
    }
}

#[test]
fn canonical_action_help_matrix_is_non_empty_and_usage_classified() {
    let actions = include_str!("fixtures/cli_v0_18_3/actions_help.stdout")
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
