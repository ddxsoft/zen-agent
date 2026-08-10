use anyhow::Result;

use crate::args::{Command, McpCommand};

use super::{CommandContext, DispatchRoute};

pub(crate) fn route(command: &McpCommand) -> DispatchRoute {
    let action = match command {
        McpCommand::List => "list",
        McpCommand::Inspect { .. } => "inspect",
        McpCommand::Enable { .. } => "enable",
        McpCommand::Disable { .. } => "disable",
        McpCommand::Check { .. } => "check",
        McpCommand::Authorize { .. } => "authorize",
        McpCommand::AuthorizationStatus { .. } => "authorization-status",
        McpCommand::RevokeAuthorization { .. } => "revoke-authorization",
        McpCommand::RegistryApply { .. } => "registry-apply",
        McpCommand::Registry { .. } => "registry",
        McpCommand::ExecutableSource { .. } => "executable-source",
    };
    DispatchRoute::new("mcp", action)
}

pub(crate) async fn dispatch(context: &CommandContext, command: McpCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Mcp { command },
    )
    .await
}
