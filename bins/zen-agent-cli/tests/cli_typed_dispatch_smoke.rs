mod support;

use zen_agent_cli::args::{
    AskArgs, CanonicalCommand, ChannelCommand, KnowledgeCommand, McpCommand, SchedulerCommand,
    SessionCommand, SkillCommand, SkillsCommand, TaskCommand,
};
use zen_agent_cli::dispatch::{dispatch_typed, ColorMode, CommandContext, OutputMode};

#[tokio::test]
async fn conversation_session_task_return_typed_outcomes() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let context =
        CommandContext::from_endpoint_with_modes(endpoint, OutputMode::Json, ColorMode::Never)?;

    let created = dispatch_typed(&context, CanonicalCommand::Session(SessionCommand::Create))
        .await
        .expect("session create outcome");
    let session_id = created.payload.data["session_id"]
        .as_str()
        .expect("typed session_id")
        .to_owned();
    assert!(!created.payload.human.is_empty());
    assert!(!created.payload.plain.is_empty());

    let asked = dispatch_typed(
        &context,
        CanonicalCommand::Ask(AskArgs {
            session_id: Some(session_id),
            message: Some("hello typed output".to_owned()),
            positional_message: None,
            each_line: false,
            skill_names: Vec::new(),
            stream: false,
            subagent_preset: None,
            parallel_research: false,
            stream_limit: 16,
        }),
    )
    .await
    .expect("ask outcome");
    assert!(
        asked.payload.data["turn_id"]
            .as_str()
            .is_some_and(|turn_id| !turn_id.is_empty()),
        "service response owns the generated turn_id"
    );
    assert!(asked.payload.data["assistant_text"].is_string());
    assert!(!asked.payload.human.is_empty());

    let tasks = dispatch_typed(
        &context,
        CanonicalCommand::Task(TaskCommand::List { json: true }),
    )
    .await
    .expect("task list outcome");
    assert!(tasks.payload.data["tasks"].as_array().is_some());

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn resource_domains_return_typed_outcomes() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let context =
        CommandContext::from_endpoint_with_modes(endpoint, OutputMode::Json, ColorMode::Never)?;
    let structured_commands = vec![
        CanonicalCommand::Skill(SkillCommand::Catalog {
            command: SkillsCommand::List {
                refresh: false,
                workspace_id: None,
            },
        }),
        CanonicalCommand::Knowledge(KnowledgeCommand::List { json: true }),
        CanonicalCommand::Scheduler(SchedulerCommand::Status { json: true }),
    ];
    for command in structured_commands {
        let outcome = dispatch_typed(&context, command)
            .await
            .expect("resource typed outcome");
        assert!(outcome.payload.data.is_object());
        assert!(!outcome.payload.human.is_empty());
    }

    for command in [
        CanonicalCommand::Mcp(McpCommand::List),
        CanonicalCommand::Channel(ChannelCommand::List),
    ] {
        let outcome = dispatch_typed(&context, command)
            .await
            .expect("resource typed outcome");
        assert!(!outcome.payload.human.is_empty());
        assert!(!outcome.payload.plain.is_empty());
    }
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}
