use anyhow::Result;

use crate::args::{Command, McpCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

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

pub(crate) async fn dispatch_typed(context: &CommandContext, command: McpCommand) -> CommandResult {
    match command {
        McpCommand::List => {
            let servers = crate::client::list_mcp_servers(context.client.endpoint().to_owned())
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::format_mcp_server_list(&servers);
            let data = serde_json::json!({
                "servers": servers.iter().map(|server| serde_json::json!({
                    "server_id": server.server_id,
                    "display_name": server.display_name,
                    "enabled": server.enabled,
                    "transport": server.transport,
                    "runtime_state": server.runtime_state,
                    "reason_code": server.reason_code,
                    "read_only": server.read_only,
                    "trust_state": server.trust_state,
                    "next_action": server.next_action,
                })).collect::<Vec<_>>()
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        command => {
            super::legacy_outcome(
                context.client.endpoint().to_owned(),
                Command::Mcp { command },
            )
            .await
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: McpCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Mcp { command },
    )
    .await
}
