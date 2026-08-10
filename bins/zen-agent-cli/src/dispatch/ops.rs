use anyhow::Result;

use crate::args::{Command, OpsCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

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
        OpsCommand::Status { .. } => {
            let snapshot =
                crate::client::fetch_status_snapshot(context.client.endpoint().to_owned())
                    .await
                    .map_err(|error| crate::output::CliError::from_client(&error))?;
            let mut session = zen_agent_presentation::ProjectionSession::new("cli:status");
            let document =
                zen_agent_presentation::project_control_plane_status(&snapshot, &mut session);
            let rendered = crate::output::presentation::format_control_plane_status(&document)
                .map_err(|message| {
                    crate::output::CliError::protocol("PRESENTATION_ERROR", message)
                })?;
            let data = crate::output::status_json_value(snapshot);
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        command => {
            super::legacy_outcome(
                context.client.endpoint().to_owned(),
                Command::Ops { command },
            )
            .await
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: OpsCommand) -> Result<()> {
    debug_assert!(!matches!(command, OpsCommand::Doctor { .. }));
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Ops { command },
    )
    .await
}
