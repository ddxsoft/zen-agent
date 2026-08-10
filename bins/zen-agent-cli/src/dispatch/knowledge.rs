use anyhow::Result;

use crate::args::{Command, KnowledgeCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) fn route(command: &KnowledgeCommand) -> DispatchRoute {
    let action = match command {
        KnowledgeCommand::List { .. } => "list",
        KnowledgeCommand::Inspect { .. } => "inspect",
        KnowledgeCommand::Check { .. } => "check",
        KnowledgeCommand::Search { .. } => "search",
    };
    DispatchRoute::new("knowledge", action)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: KnowledgeCommand,
) -> CommandResult {
    match command {
        KnowledgeCommand::List { .. } => {
            let snapshot = crate::sanitize_knowledge_list(
                crate::client::list_knowledge_backends(context.client.endpoint().to_owned())
                    .await
                    .map_err(|error| crate::output::CliError::from_client(&error))?,
            );
            let rendered = crate::format_knowledge_list(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        command => {
            super::legacy_outcome(
                context.client.endpoint().to_owned(),
                Command::Knowledge { command },
            )
            .await
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: KnowledgeCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Knowledge { command },
    )
    .await
}
