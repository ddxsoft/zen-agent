use clap::Parser;
use zen_agent_cli::args::Cli;
use zen_agent_cli::compatibility::normalize;
use zen_agent_cli::dispatch::{route_command, DispatchRoute};

fn route(argv: &[&str]) -> DispatchRoute {
    let command = Cli::try_parse_from(argv).expect("parse route case").command;
    let normalized = normalize(command).expect("normalize route case");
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
