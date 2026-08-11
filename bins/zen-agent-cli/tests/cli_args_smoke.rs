//! M2 clap args integration smoke (library exports + binary help parity).
//! Detailed clap parsing cases live in `args::parsing_tests` unit tests
//! because `#[command(subcommand)]` fields cannot be `pub` (rustc E0449).

use clap::Parser;
use zen_agent_cli::args::{Cli, Command, KnowledgeCommand, OpsCommand};

#[test]
fn args_module_exports_cli_and_parses_ops_status() {
    let cli = Cli::try_parse_from(["zen", "ops", "status"]).expect("parse ops status");
    assert!(matches!(
        cli.command,
        Some(Command::Ops {
            command: OpsCommand::Status { json: false }
        })
    ));
}

#[test]
fn args_module_parses_knowledge_search_backend_repeat() {
    let cli = Cli::try_parse_from([
        "zen",
        "knowledge",
        "search",
        "q1",
        "--backend",
        "b1",
        "--backend",
        "b2",
        "--json",
    ])
    .expect("parse knowledge search");
    match cli.command {
        Some(Command::Knowledge {
            command:
                KnowledgeCommand::Search {
                    query,
                    backend_ids,
                    json,
                },
        }) => {
            assert_eq!(query, "q1");
            assert_eq!(backend_ids, vec!["b1".to_owned(), "b2".to_owned()]);
            assert!(json);
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn args_root_help_matches_m1_golden_bytes() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
        .arg("--help")
        .output()
        .expect("run zen --help");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let actual = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        actual,
        include_str!("fixtures/cli_contract/root_help.stdout")
    );
}
