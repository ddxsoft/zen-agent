use anyhow::Result;

use crate::args::{Command, KnowledgeCommand};

use super::{CommandContext, DispatchRoute};

pub(crate) fn route(command: &KnowledgeCommand) -> DispatchRoute {
    let action = match command {
        KnowledgeCommand::List { .. } => "list",
        KnowledgeCommand::Inspect { .. } => "inspect",
        KnowledgeCommand::Check { .. } => "check",
        KnowledgeCommand::Search { .. } => "search",
    };
    DispatchRoute::new("knowledge", action)
}

pub(crate) async fn dispatch(context: &CommandContext, command: KnowledgeCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Knowledge { command },
    )
    .await
}
