use anyhow::Result;

use crate::args::{Command, OpsCommand};

use super::{CommandContext, DispatchRoute};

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

pub(crate) async fn dispatch(context: &CommandContext, command: OpsCommand) -> Result<()> {
    debug_assert!(!matches!(command, OpsCommand::Doctor { .. }));
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Ops { command },
    )
    .await
}
