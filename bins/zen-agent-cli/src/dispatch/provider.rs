use crate::args::ProviderCommand;

use super::{CommandContext, CommandResult};

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: ProviderCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        ProviderCommand::Status => crate::run_provider_status_command(endpoint).await,
        ProviderCommand::Profiles => crate::run_provider_profiles_command(endpoint).await,
        ProviderCommand::Check { profile_name } => {
            crate::run_provider_check_command(endpoint, profile_name).await
        }
        ProviderCommand::SwitchProfile { profile_name } => {
            crate::run_switch_provider_profile_command(endpoint, profile_name).await
        }
    };
    super::rendered_outcome(result)
}
