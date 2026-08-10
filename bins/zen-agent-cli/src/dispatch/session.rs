use anyhow::Result;

use crate::args::{Command, SessionCommand};

use super::{CommandContext, DispatchRoute};

pub(crate) fn route(command: &SessionCommand) -> DispatchRoute {
    let action = match command {
        SessionCommand::Create => "create",
        SessionCommand::Inspect { .. } => "inspect",
        SessionCommand::Transcript { .. } => "transcript",
        SessionCommand::Interrupt { .. } => "interrupt",
        SessionCommand::Resume { .. } => "resume",
        SessionCommand::Events { .. } => "events",
        SessionCommand::Skills { .. } => "skills",
    };
    DispatchRoute::new("session", action)
}

pub(crate) async fn dispatch(context: &CommandContext, command: SessionCommand) -> Result<()> {
    let legacy = match command {
        SessionCommand::Create => Command::StartSession,
        SessionCommand::Inspect {
            session_id,
            after_sequence_no,
            limit,
            json,
        } => Command::InspectSession {
            session_id,
            after_sequence_no,
            limit,
            json,
        },
        SessionCommand::Transcript { session_id, json } => Command::Transcript { session_id, json },
        SessionCommand::Interrupt { session_id } => Command::InterruptSession { session_id },
        SessionCommand::Resume { session_id } => Command::ResumeSession { session_id },
        SessionCommand::Events {
            session_id,
            after_sequence_no,
            replay_limit,
            limit,
        } => Command::WatchEvents {
            session_id,
            after_sequence_no,
            replay_limit,
            limit,
        },
        SessionCommand::Skills { command } => Command::SessionSkills { command },
    };
    super::run_cli_command(context.client.endpoint().to_owned(), legacy).await
}
