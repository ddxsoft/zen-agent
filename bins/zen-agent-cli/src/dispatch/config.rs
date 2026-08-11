use anyhow::Result;

use crate::args::{ConfigCommand, ConfigModelCommand};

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
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: ConfigCommand,
) -> CommandResult {
    match command {
        ConfigCommand::Models => super::rendered_outcome(
            crate::run_models_command(context.client.endpoint().to_owned()).await,
        ),
        ConfigCommand::Provider { command } => {
            super::provider::dispatch_typed(context, command).await
        }
        ConfigCommand::Model { command } => match command {
            ConfigModelCommand::Switch { model } => super::rendered_outcome(
                crate::run_switch_model_command(context.client.endpoint().to_owned(), model).await,
            ),
        },
        ConfigCommand::Runtime { command } => super::sources::runtime(context, command).await,
        ConfigCommand::Dependency { command } => super::sources::dependency(context, command).await,
        ConfigCommand::ExternalSourceTrust { command } => {
            super::sources::external_trust(context, command).await
        }
        ConfigCommand::Profile { command } => {
            super::profile::dispatch_typed(context, command).await
        }
        ConfigCommand::Autonomy { command } => {
            super::autonomy::dispatch_typed(context, command).await
        }
    }
}
