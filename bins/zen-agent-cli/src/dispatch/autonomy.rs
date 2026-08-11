use crate::args::{AutonomyAuditCommand, AutonomyCommand, AutonomyLevelCommand, DelegationCommand};

use super::{CommandContext, CommandResult};

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: AutonomyCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        AutonomyCommand::Level { command } => match command {
            AutonomyLevelCommand::Set {
                workspace_id,
                level,
            } => crate::run_autonomy_level_set_command(endpoint, workspace_id, level).await,
            AutonomyLevelCommand::Get { workspace_id } => {
                crate::run_autonomy_level_get_command(endpoint, workspace_id).await
            }
        },
        AutonomyCommand::Delegation { command } => match command {
            DelegationCommand::Grant {
                workspace_id,
                goal_id,
                level,
                actions,
                tools,
                channels,
                expires_at,
                reason,
            } => {
                crate::run_delegation_grant_command(
                    endpoint,
                    crate::client::GrantDelegationScopeCommand {
                        workspace_id,
                        goal_id,
                        autonomy_level: level,
                        allowed_actions: actions,
                        allowed_tools: tools,
                        allowed_channels: channels,
                        starts_at: String::new(),
                        expires_at,
                        grant_reason: reason,
                    },
                )
                .await
            }
            DelegationCommand::List {
                workspace_id,
                state,
                limit,
            } => crate::run_delegation_list_command(endpoint, workspace_id, state, limit).await,
            DelegationCommand::Revoke {
                delegation_scope_id,
                reason,
            } => crate::run_delegation_revoke_command(endpoint, delegation_scope_id, reason).await,
        },
        AutonomyCommand::Decide {
            workspace_id,
            action_kind,
            goal_id,
            session_id,
            channel_adapter_id,
            tool_name,
            reason,
        } => {
            crate::run_autonomy_decide_command(
                endpoint,
                crate::client::DecideAutonomyCommand {
                    workspace_id,
                    action_kind,
                    goal_id,
                    session_id,
                    channel_adapter_id,
                    tool_name,
                    reason,
                },
            )
            .await
        }
        AutonomyCommand::Audit { command } => match command {
            AutonomyAuditCommand::List {
                workspace_id,
                limit,
            } => crate::run_autonomy_audit_list_command(endpoint, workspace_id, limit).await,
        },
    };
    super::rendered_outcome(result)
}
