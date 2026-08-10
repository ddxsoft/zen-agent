use clap::Parser;
use zen_agent_cli::args::Cli;
use zen_agent_cli::compatibility::normalize;
use zen_agent_cli::dispatch::{route_command, DispatchRoute};

fn route(argv: &[&str]) -> DispatchRoute {
    let command = Cli::try_parse_from(argv).expect("parse route case").command;
    let normalized =
        normalize(command.expect("route argv has a command")).expect("normalize route case");
    route_command(&normalized.command).expect("command must have a domain route")
}

#[test]
fn conversation_and_work_domains_share_dispatch() {
    let cases = [
        (
            vec!["zen", "prompt", "session-1", "hello"],
            vec!["zen", "ask", "--session-id", "session-1", "hello"],
            DispatchRoute::new("chat", "ask"),
        ),
        (
            vec!["zen", "start-session"],
            vec!["zen", "session", "create"],
            DispatchRoute::new("session", "create"),
        ),
        (
            vec!["zen", "inspect-session", "session-1"],
            vec!["zen", "session", "inspect", "session-1"],
            DispatchRoute::new("session", "inspect"),
        ),
        (
            vec!["zen", "tasks"],
            vec!["zen", "task", "list"],
            DispatchRoute::new("task", "list"),
        ),
        (
            vec!["zen", "task", "task-1"],
            vec!["zen", "task", "get", "task-1"],
            DispatchRoute::new("task", "get"),
        ),
        (
            vec!["zen", "watch-task", "task-1"],
            vec!["zen", "task", "watch", "task-1"],
            DispatchRoute::new("task", "watch"),
        ),
        (
            vec!["zen", "task-graph", "inspect", "task-1"],
            vec!["zen", "task", "graph", "inspect", "task-1"],
            DispatchRoute::new("task", "graph"),
        ),
    ];

    for (legacy, canonical, expected) in cases {
        assert_eq!(route(&legacy), expected);
        assert_eq!(route(&canonical), expected);
    }
}

#[test]
fn resource_domains_share_dispatch() {
    let cases = [
        (
            vec!["zen", "skills", "list"],
            vec!["zen", "skill", "catalog", "list"],
            DispatchRoute::new("skill", "catalog"),
        ),
        (
            vec!["zen", "skill-packages", "list"],
            vec!["zen", "skill", "packages", "list"],
            DispatchRoute::new("skill", "packages"),
        ),
        (
            vec!["zen", "extensions"],
            vec!["zen", "skill", "extensions"],
            DispatchRoute::new("skill", "extensions"),
        ),
        (
            vec!["zen", "registry", "list"],
            vec!["zen", "mcp", "registry", "list"],
            DispatchRoute::new("mcp", "registry"),
        ),
        (
            vec!["zen", "gateway-send", "adapter-1", "thread-1", "hello"],
            vec![
                "zen",
                "channel",
                "gateway-send",
                "adapter-1",
                "thread-1",
                "hello",
            ],
            DispatchRoute::new("channel", "gateway-send"),
        ),
    ];

    for (legacy, canonical, expected) in cases {
        assert_eq!(route(&legacy), expected);
        assert_eq!(route(&canonical), expected);
    }

    let canonical_only = [
        (
            vec!["zen", "mcp", "list"],
            DispatchRoute::new("mcp", "list"),
        ),
        (
            vec!["zen", "channel", "list"],
            DispatchRoute::new("channel", "list"),
        ),
        (
            vec!["zen", "knowledge", "list"],
            DispatchRoute::new("knowledge", "list"),
        ),
        (
            vec!["zen", "scheduler", "status"],
            DispatchRoute::new("scheduler", "status"),
        ),
    ];

    for (argv, expected) in canonical_only {
        assert_eq!(route(&argv), expected);
    }
}

#[test]
fn ops_config_and_call_share_dispatch() {
    let cases = [
        (
            vec!["zen", "status"],
            vec!["zen", "ops", "status"],
            DispatchRoute::new("ops", "status"),
        ),
        (
            vec!["zen", "remembered-approvals"],
            vec!["zen", "ops", "approval", "remembered"],
            DispatchRoute::new("ops", "approval"),
        ),
        (
            vec!["zen", "models"],
            vec!["zen", "config", "models"],
            DispatchRoute::new("config", "models"),
        ),
        (
            vec!["zen", "provider-status"],
            vec!["zen", "config", "provider", "status"],
            DispatchRoute::new("config", "provider"),
        ),
    ];

    for (legacy, canonical, expected) in cases {
        assert_eq!(route(&legacy), expected);
        assert_eq!(route(&canonical), expected);
    }

    assert_eq!(
        route(&["zen", "call", "--method", "system.status"]),
        DispatchRoute::new("call", "invoke")
    );
}
