use anyhow::Result;

use crate::args::ProgramCommand;

use super::{CommandContext, CommandResult, DispatchRoute};

pub(crate) fn route(command: &ProgramCommand) -> DispatchRoute {
    let action = match command {
        ProgramCommand::List { .. } => "list",
    };
    DispatchRoute::new("program", action)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: ProgramCommand,
) -> CommandResult {
    match command {
        ProgramCommand::List { json } => {
            let snapshot = crate::client::list_programs(context.client.endpoint().to_owned())
                .await
                .map_err(|e| crate::output::CliError::from_client(&e))?;
            let human = crate::output::format_program_list(&snapshot);
            let legacy = if json {
                Some(
                    crate::output::format_program_list_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, human, legacy)
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: ProgramCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}
