use anyhow::Result;

use crate::args::OpsCommand;

use super::{CommandContext, CommandResult, DispatchRoute};

pub(crate) fn route(command: &OpsCommand) -> DispatchRoute {
    let action = match command {
        OpsCommand::Status { .. } => "status",
        OpsCommand::Doctor { .. } => "doctor",
        OpsCommand::Compatibility => "compatibility",
        OpsCommand::Readiness { .. } => "readiness",
        OpsCommand::Diagnostics { .. } => "diagnostics",
        OpsCommand::Approval { .. } => "approval",
        OpsCommand::Stewardship { .. } => "stewardship",
        OpsCommand::MemoryEvidence { .. } => "memory-evidence",
        OpsCommand::Memory { .. } => "memory",
    };
    DispatchRoute::new("ops", action)
}

pub(crate) async fn dispatch_typed(context: &CommandContext, command: OpsCommand) -> CommandResult {
    match command {
        OpsCommand::Status { json } => super::rendered_outcome(if json {
            crate::run_status_json_command(context.client.endpoint().to_owned()).await
        } else {
            crate::run_status_command(context.client.endpoint().to_owned()).await
        }),
        OpsCommand::Doctor { .. } => {
            unreachable!("canonical doctor is handled before endpoint resolution")
        }
        OpsCommand::Compatibility => super::rendered_outcome(
            crate::run_compatibility_command(context.client.endpoint().to_owned()).await,
        ),
        OpsCommand::Readiness {
            session_id,
            prompt_text,
            skill_names,
            shell_command,
            path,
            json,
        } => super::rendered_outcome(
            crate::run_readiness_command(
                context.client.endpoint().to_owned(),
                crate::client::ReadinessCommand {
                    session_id,
                    prompt_text,
                    skill_names,
                    shell_command,
                    path,
                },
                json,
            )
            .await,
        ),
        OpsCommand::Approval { command } => super::approval::dispatch_typed(context, command).await,
        OpsCommand::Diagnostics { command } => {
            super::diagnostics::dispatch_typed(context, command).await
        }
        OpsCommand::Stewardship { command } => {
            super::stewardship::dispatch_typed(context, command).await
        }
        OpsCommand::MemoryEvidence {
            workspace_id,
            goal_id,
            session_id,
            scope,
            limit,
        } => {
            super::memory::evidence(context, workspace_id, goal_id, session_id, scope, limit).await
        }
        OpsCommand::Memory { command } => super::memory::dispatch_typed(context, command).await,
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: OpsCommand) -> Result<()> {
    debug_assert!(!matches!(command, OpsCommand::Doctor { .. }));
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}
