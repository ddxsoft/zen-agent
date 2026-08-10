use anyhow::Result;

use crate::args::{Command, SchedulerCommand};

use super::{CommandContext, DispatchRoute};

pub(crate) fn route(command: &SchedulerCommand) -> DispatchRoute {
    let action = match command {
        SchedulerCommand::Status { .. } => "status",
        SchedulerCommand::Queue { .. } => "queue",
        SchedulerCommand::Inspect { .. } => "inspect",
        SchedulerCommand::Retry { .. } => "retry",
        SchedulerCommand::Cancel { .. } => "cancel",
        SchedulerCommand::RecoverStale { .. } => "recover-stale",
    };
    DispatchRoute::new("scheduler", action)
}

pub(crate) async fn dispatch(context: &CommandContext, command: SchedulerCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Scheduler { command },
    )
    .await
}
