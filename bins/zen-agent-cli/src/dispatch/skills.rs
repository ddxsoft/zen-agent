use anyhow::Result;

use crate::args::{Command, SkillCommand};

use super::{CommandContext, DispatchRoute};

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

pub(crate) async fn dispatch(context: &CommandContext, command: SkillCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Skill { command },
    )
    .await
}
