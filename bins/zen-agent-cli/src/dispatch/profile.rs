use crate::args::ProfileCommand;

use super::{CommandContext, CommandResult};

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: ProfileCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        ProfileCommand::List { state, limit } => {
            crate::run_profile_list_command(endpoint, state, limit as usize).await
        }
        ProfileCommand::Get { profile_fact_id } => {
            crate::run_profile_get_command(endpoint, profile_fact_id).await
        }
        ProfileCommand::Explain { profile_fact_id } => {
            crate::run_profile_explain_command(endpoint, profile_fact_id).await
        }
        ProfileCommand::Disable {
            profile_fact_id,
            reason,
        } => crate::run_profile_disable_command(endpoint, profile_fact_id, reason).await,
        ProfileCommand::Reset => crate::run_profile_reset_command(endpoint).await,
    };
    super::rendered_outcome(result)
}
