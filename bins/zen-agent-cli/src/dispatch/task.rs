use anyhow::Result;

use crate::args::{Command, TaskArgs, TaskCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) fn route(command: &TaskCommand) -> DispatchRoute {
    let action = match command {
        TaskCommand::List { .. } => "list",
        TaskCommand::Get { .. } => "get",
        TaskCommand::Inspect { .. } => "inspect",
        TaskCommand::Cancel { .. } => "cancel",
        TaskCommand::Watch { .. } => "watch",
        TaskCommand::Graph { .. } => "graph",
    };
    DispatchRoute::new("task", action)
}

pub(crate) async fn dispatch(context: &CommandContext, command: TaskCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Task(TaskArgs {
            command: Some(command),
            legacy_task_id: None,
        }),
    )
    .await
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: TaskCommand,
) -> CommandResult {
    match command {
        TaskCommand::List { .. } => {
            let tasks = crate::client::list_tasks(context.client.endpoint().to_owned())
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let mut session = zen_agent_presentation::ProjectionSession::new("cli:tasks");
            let document = zen_agent_presentation::project_tasks(&tasks, &mut session);
            let rendered = crate::output::presentation::format_tasks(&document)
                .map_err(|message| crate::output::CliError::usage("PRESENTATION_ERROR", message))?;
            let data = serde_json::json!({
                "tasks": tasks.iter().map(|task| serde_json::json!({
                    "task_id": task.task_id,
                    "session_id": task.session_id,
                    "state": task.lifecycle_state,
                    "workspace_id": task.workspace_id,
                })).collect::<Vec<_>>()
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        command => {
            super::legacy_outcome(
                context.client.endpoint().to_owned(),
                Command::Task(TaskArgs {
                    command: Some(command),
                    legacy_task_id: None,
                }),
            )
            .await
        }
    }
}
