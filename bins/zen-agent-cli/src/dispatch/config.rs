use anyhow::Result;

use crate::args::{Command, ConfigCommand};

use super::{CommandContext, CommandResult, DispatchRoute};

pub(crate) fn route(command: &ConfigCommand) -> DispatchRoute {
    let action = match command {
        ConfigCommand::Models => "models",
        ConfigCommand::Provider { .. } => "provider",
        ConfigCommand::Model { .. } => "model",
        ConfigCommand::Runtime { .. } => "runtime",
        ConfigCommand::Dependency { .. } => "dependency",
        ConfigCommand::ExternalSourceTrust { .. } => "external-source-trust",
        ConfigCommand::Profile { .. } => "profile",
        ConfigCommand::Autonomy { .. } => "autonomy",
    };
    DispatchRoute::new("config", action)
}

pub(crate) async fn dispatch(context: &CommandContext, command: ConfigCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Config { command },
    )
    .await
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: ConfigCommand,
) -> CommandResult {
    super::legacy_outcome(
        context.client.endpoint().to_owned(),
        Command::Config { command },
    )
    .await
}
