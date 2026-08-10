use anyhow::Result;

use crate::args::{Command, SchedulerCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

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

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: SchedulerCommand,
) -> CommandResult {
    match command {
        SchedulerCommand::Status { .. } => {
            let status = crate::client::get_scheduler_status(context.client.endpoint().to_owned())
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::format_scheduler_status(&status);
            let data = serde_json::to_value(&status)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        command => {
            super::legacy_outcome(
                context.client.endpoint().to_owned(),
                Command::Scheduler { command },
            )
            .await
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: SchedulerCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Scheduler { command },
    )
    .await
}
