use anyhow::Result;

use crate::args::{Command, TaskArgs, TaskCommand};

use super::{CommandContext, DispatchRoute};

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
