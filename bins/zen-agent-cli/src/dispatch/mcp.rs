use anyhow::Result;

use crate::args::{ExecutableSourceCommand, McpCommand, RegistryCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) fn route(command: &McpCommand) -> DispatchRoute {
    let action = match command {
        McpCommand::List => "list",
        McpCommand::Connect { .. } => "connect",
        McpCommand::Disconnect { .. } => "disconnect",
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
    let selected_route = route(&command);
    match command {
        McpCommand::Connect {
            server_id,
            session_id,
        }
        | McpCommand::Disconnect {
            server_id,
            session_id,
        } => {
            let action = if selected_route.action == "disconnect" {
                "__disconnect"
            } else {
                "__connect"
            };
            let snapshot = crate::client::submit_prompt(
                context.client.endpoint().to_owned(),
                session_id,
                format!("tool:mcp.{server_id}.{action} {{}}"),
            )
            .await
            .map_err(|error| crate::output::CliError::from_client(&error))?;
            let data = serde_json::json!({"task_state": snapshot.task_lifecycle_state, "reply": snapshot.assistant_text});
            Ok(CommandOutcome::success(CommandPayload::text(
                data.clone(),
                data.to_string(),
            )))
        }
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
                    "config_digest": server.config_digest,
                    "catalog_digest": server.catalog_digest,
                    "tool_count": server.latest_check.as_ref().map(|check| check.tool_count),
                    "read_only": server.read_only,
                    "trust_state": server.trust_state,
                    "next_action": server.next_action,
                })).collect::<Vec<_>>()
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        McpCommand::Inspect { server_id } => super::rendered_outcome(
            crate::run_mcp_inspect_command(context.client.endpoint().to_owned(), server_id).await,
        ),
        McpCommand::Enable { server_id } => super::rendered_outcome(
            crate::run_mcp_set_enabled_command(
                context.client.endpoint().to_owned(),
                server_id,
                true,
                "operator enabled".to_owned(),
            )
            .await,
        ),
        McpCommand::Disable { server_id, reason } => super::rendered_outcome(
            crate::run_mcp_set_enabled_command(
                context.client.endpoint().to_owned(),
                server_id,
                false,
                reason,
            )
            .await,
        ),
        McpCommand::Check { server_id } => super::rendered_outcome(
            crate::run_mcp_check_command(context.client.endpoint().to_owned(), server_id).await,
        ),
        McpCommand::Authorize { pkce, server_id } => super::rendered_outcome(
            crate::run_mcp_authorize_command(context.client.endpoint().to_owned(), server_id, pkce)
                .await,
        ),
        McpCommand::AuthorizationStatus { server_id } => super::rendered_outcome(
            crate::run_mcp_authorization_status_command(
                context.client.endpoint().to_owned(),
                server_id,
            )
            .await,
        ),
        McpCommand::RevokeAuthorization { server_id } => super::rendered_outcome(
            crate::run_mcp_revoke_authorization_command(
                context.client.endpoint().to_owned(),
                server_id,
            )
            .await,
        ),
        McpCommand::RegistryApply {
            workspace_id,
            candidate_id,
            draft_digest,
            expected_config_revision,
        } => super::rendered_outcome(
            crate::run_mcp_registry_apply_command(
                context.client.endpoint().to_owned(),
                workspace_id,
                candidate_id,
                draft_digest,
                expected_config_revision,
            )
            .await,
        ),
        McpCommand::Registry { command } => {
            dispatch_registry(context.client.endpoint().to_owned(), command).await
        }
        McpCommand::ExecutableSource { command } => {
            dispatch_executable_source(context.client.endpoint().to_owned(), command).await
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: McpCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

async fn dispatch_registry(endpoint: String, command: RegistryCommand) -> CommandResult {
    let result = match command {
        RegistryCommand::List => crate::run_registry_list_command(endpoint).await,
        RegistryCommand::Inspect { registry_id } => {
            crate::run_registry_inspect_command(endpoint, registry_id).await
        }
        RegistryCommand::Refresh { registry_id } => {
            crate::run_registry_refresh_command(endpoint, registry_id).await
        }
        RegistryCommand::Catalog { registry_id } => {
            crate::run_registry_catalog_command(endpoint, registry_id).await
        }
        RegistryCommand::Entry {
            registry_id,
            entry_id,
        } => crate::run_registry_entry_command(endpoint, registry_id, entry_id).await,
        RegistryCommand::Review {
            registry_id,
            entry_id,
        } => crate::run_registry_review_command(endpoint, registry_id, entry_id).await,
        RegistryCommand::ApproveReview {
            review_id,
            reviewed_by,
            note,
        } => {
            crate::run_registry_approve_review_command(endpoint, review_id, reviewed_by, note).await
        }
        RegistryCommand::RejectReview {
            review_id,
            reviewed_by,
            note,
        } => {
            crate::run_registry_reject_review_command(endpoint, review_id, reviewed_by, note).await
        }
        RegistryCommand::Proposals => crate::run_registry_proposals_command(endpoint).await,
    };
    super::rendered_outcome(result)
}

async fn dispatch_executable_source(
    endpoint: String,
    command: ExecutableSourceCommand,
) -> CommandResult {
    let result = match command {
        ExecutableSourceCommand::Inspect {
            source_kind,
            source_id,
        } => crate::run_executable_source_inspect_command(endpoint, source_kind, source_id).await,
        ExecutableSourceCommand::Enable {
            source_kind,
            source_id,
        } => {
            crate::run_executable_source_lifecycle_command(
                endpoint,
                source_kind,
                source_id,
                "enable".to_owned(),
                "operator enabled".to_owned(),
                "none".to_owned(),
            )
            .await
        }
        ExecutableSourceCommand::Disable {
            source_kind,
            source_id,
            reason,
        } => {
            crate::run_executable_source_lifecycle_command(
                endpoint,
                source_kind,
                source_id,
                "disable".to_owned(),
                reason,
                "none".to_owned(),
            )
            .await
        }
        ExecutableSourceCommand::Degrade {
            source_kind,
            source_id,
            reason,
        } => {
            crate::run_executable_source_lifecycle_command(
                endpoint,
                source_kind,
                source_id,
                "degrade".to_owned(),
                reason,
                "evidence_only".to_owned(),
            )
            .await
        }
        ExecutableSourceCommand::Recover {
            source_kind,
            source_id,
        } => {
            crate::run_executable_source_lifecycle_command(
                endpoint,
                source_kind,
                source_id,
                "recover".to_owned(),
                "operator recovered".to_owned(),
                "none".to_owned(),
            )
            .await
        }
        ExecutableSourceCommand::RollbackEvidence {
            source_kind,
            source_id,
            reason,
        } => {
            crate::run_executable_source_lifecycle_command(
                endpoint,
                source_kind,
                source_id,
                "rollback_evidence".to_owned(),
                reason,
                "evidence_only".to_owned(),
            )
            .await
        }
    };
    super::rendered_outcome(result)
}
