use anyhow::Result;

use crate::args::{Command, SkillCommand, SkillsCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) fn route(command: &SkillCommand) -> DispatchRoute {
    let action = match command {
        SkillCommand::Catalog { .. } => "catalog",
        SkillCommand::Packages { .. } => "packages",
        SkillCommand::Candidates { .. } => "candidates",
        SkillCommand::LearningIntents { .. } => "learning-intents",
        SkillCommand::Lifecycle { .. } => "lifecycle",
        SkillCommand::Extensions => "extensions",
    };
    DispatchRoute::new("skill", action)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: SkillCommand,
) -> CommandResult {
    match command {
        SkillCommand::Catalog {
            command: SkillsCommand::List { refresh, .. },
        } => {
            let snapshot =
                crate::client::list_skill_catalog(context.client.endpoint().to_owned(), refresh)
                    .await
                    .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::format_skill_catalog_list(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        command => {
            super::legacy_outcome(
                context.client.endpoint().to_owned(),
                Command::Skill { command },
            )
            .await
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: SkillCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Skill { command },
    )
    .await
}
