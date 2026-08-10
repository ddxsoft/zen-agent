use anyhow::Result;

use crate::args::{Command, SessionCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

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

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: SessionCommand,
) -> CommandResult {
    match command {
        SessionCommand::Create => {
            let snapshot = crate::client::start_session(context.client.endpoint().to_owned())
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format!(
                concat!(
                    "session_id: {session_id}\n",
                    "state: {state}\n",
                    "workspace_id: {workspace_id}\n",
                    "runtime_event_count: {runtime_event_count}\n",
                    "last_event_type: {last_event_type}\n"
                ),
                session_id = snapshot.session_id,
                state = snapshot.lifecycle_state,
                workspace_id = snapshot.workspace_id,
                runtime_event_count = snapshot.runtime_event_count,
                last_event_type = snapshot.last_event_type,
            );
            let data = serde_json::json!({
                "session_id": snapshot.session_id,
                "state": snapshot.lifecycle_state,
                "workspace_id": snapshot.workspace_id,
                "runtime_event_count": snapshot.runtime_event_count,
                "last_event_type": snapshot.last_event_type,
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        command => {
            let legacy = match command {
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
                SessionCommand::Transcript { session_id, json } => {
                    Command::Transcript { session_id, json }
                }
                SessionCommand::Interrupt { session_id } => {
                    Command::InterruptSession { session_id }
                }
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
                SessionCommand::Create => unreachable!("create handled above"),
            };
            super::legacy_outcome(context.client.endpoint().to_owned(), legacy).await
        }
    }
}
