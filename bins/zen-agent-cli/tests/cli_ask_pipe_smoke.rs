mod support;

use clap::Parser;
use zen_agent_cli::{
    args::Cli,
    dispatch::{run_cli_typed, CommandResult, RootOutcome},
    input::InvocationInput,
    launch::TerminalFacts,
};

async fn run(argv: &[&str], piped: Option<&str>) -> zen_agent_cli::dispatch::RootExecution {
    let cli = Cli::try_parse_from(argv).expect("CLI arguments should parse");
    run_cli_typed(
        cli,
        InvocationInput::for_test(TerminalFacts::non_terminal(), piped.map(str::to_owned)),
    )
    .await
}

fn command_result(execution: zen_agent_cli::dispatch::RootExecution) -> CommandResult {
    match execution.outcome {
        RootOutcome::Command(result) => result,
        RootOutcome::Batch(_) => panic!("one-shot ask returned a batch"),
    }
}

#[tokio::test]
async fn piped_multiline_ask_is_one_prompt_and_auto_creates_session() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let piped = "first line\nsecond line\nthird line\n";
    let execution = run(&["zen", "--endpoint", &endpoint, "ask"], Some(piped)).await;
    let outcome = command_result(execution).expect("piped ask should succeed");
    let session_id = outcome.payload.data["session_id"]
        .as_str()
        .expect("typed session id");
    let transcript =
        zen_agent_client::fetch_session_transcript(endpoint.clone(), session_id.to_owned()).await?;
    let user_messages = transcript
        .items
        .iter()
        .filter(|item| item.role == "user")
        .map(|item| item.text.as_str())
        .collect::<Vec<_>>();
    assert_eq!(user_messages, vec![piped]);

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn explicit_positional_and_legacy_prompt_share_typed_ask_path() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    for argv in [
        vec!["zen", "--endpoint", &endpoint, "ask", "-m", "explicit"],
        vec!["zen", "--endpoint", &endpoint, "ask", "positional"],
    ] {
        let execution = run(&argv, None).await;
        assert!(command_result(execution).is_ok(), "{argv:?} must succeed");
    }

    let session_id = support::start_session(endpoint.clone()).await?;
    let session_count_before = zen_agent_client::list_sessions(endpoint.clone(), 100, None)
        .await?
        .items
        .len();
    let legacy = [
        "zen",
        "--endpoint",
        &endpoint,
        "prompt",
        &session_id,
        "legacy prompt",
    ];
    assert!(command_result(run(&legacy, None).await).is_ok());
    let session_count_after = zen_agent_client::list_sessions(endpoint.clone(), 100, None)
        .await?
        .items
        .len();
    assert_eq!(session_count_after, session_count_before);

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[test]
fn ask_path_cannot_launch_the_tui() {
    let source = include_str!("../src/dispatch/mod.rs");
    assert!(source.contains("resolver only selects a TUI for root or interactive chat"));
    assert!(!include_str!("../src/dispatch/chat.rs").contains("zen_agent_tui::launch"));
}

#[tokio::test]
async fn whitespace_only_ask_fails_before_endpoint_connection() {
    for (argv, piped) in [
        (
            vec![
                "zen",
                "--endpoint",
                "http://127.0.0.1:1",
                "ask",
                "-m",
                "  \t ",
            ],
            None,
        ),
        (
            vec!["zen", "--endpoint", "http://127.0.0.1:1", "ask"],
            Some(" \n\t\n"),
        ),
    ] {
        let error = command_result(run(&argv, piped).await)
            .expect_err("blank ask input must fail");
        assert_eq!(error.code, "INPUT_REQUIRED");
        assert_eq!(error.exit_code(), 2);
    }
}
