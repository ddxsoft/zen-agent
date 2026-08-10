mod support;

use clap::Parser;
use zen_agent_cli::{
    args::Cli,
    dispatch::{run_cli_typed, RootOutcome},
    input::InvocationInput,
    launch::TerminalFacts,
};

#[tokio::test]
async fn ask_request_uses_empty_turn_and_service_owns_generated_turn() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let cli = Cli::try_parse_from([
        "zen",
        "--endpoint",
        &endpoint,
        "ask",
        "-m",
        "turn ownership",
    ])?;
    let execution = run_cli_typed(
        cli,
        InvocationInput::for_test(TerminalFacts::non_terminal(), None),
    )
    .await;
    let RootOutcome::Command(result) = execution.outcome else {
        panic!("one-shot ask returned a batch")
    };
    let outcome = result.expect("ask should succeed");
    assert!(
        outcome.payload.data["turn_id"]
            .as_str()
            .is_some_and(|turn_id| !turn_id.is_empty()),
        "service response must own a generated turn id"
    );

    let dispatch = include_str!("../src/dispatch/chat.rs");
    assert!(dispatch.contains("async fn submit_ask_once"));
    assert!(dispatch.contains("submit_prompt_with_skills"));
    assert!(!dispatch.contains("submit_prompt_with_turn"));
    let client = include_str!("../../../crates/zen-agent-client/src/session.rs");
    assert!(client.contains(
        "submit_prompt_request(\n        endpoint,\n        session_id,\n        String::new(),"
    ));

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}
