use anyhow::Result;

use crate::args::{SessionCommand, SessionSkillsCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) fn route(command: &SessionCommand) -> DispatchRoute {
    let action = match command {
        SessionCommand::Create => "create",
        SessionCommand::CreateWithInputs { .. } => "create-with-inputs",
        SessionCommand::Files { .. } => "files",
        SessionCommand::Repository { .. } => "repository",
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
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: SessionCommand,
) -> CommandResult {
    match command {
        SessionCommand::Repository {
            workspace_id,
            command,
        } => super::rendered_outcome(
            crate::commands::session::run_repository_command(
                context.client.endpoint(),
                &workspace_id,
                command,
            )
            .await,
        ),
        SessionCommand::CreateWithInputs {
            workspace_id,
            inputs,
        } => super::rendered_outcome(
            crate::commands::session::run_workspace_session_command(
                context.client.endpoint(),
                &workspace_id,
                inputs,
            )
            .await,
        ),
        SessionCommand::Files {
            workspace_id,
            command,
        } => super::rendered_outcome(
            crate::commands::session::run_workspace_files_command(
                context.client.endpoint(),
                &workspace_id,
                command,
            )
            .await,
        ),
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
        SessionCommand::Inspect {
            session_id,
            after_sequence_no,
            limit,
            json,
        } => {
            let endpoint = context.client.endpoint().to_owned();
            if json {
                super::rendered_outcome(
                    crate::run_inspect_session_json_command(
                        endpoint,
                        session_id,
                        after_sequence_no,
                        limit,
                    )
                    .await,
                )
            } else {
                super::rendered_outcome(
                    crate::run_inspect_session_command(
                        endpoint,
                        session_id,
                        after_sequence_no,
                        limit,
                    )
                    .await,
                )
            }
        }
        SessionCommand::Transcript { session_id, json } => {
            let endpoint = context.client.endpoint().to_owned();
            if json {
                super::rendered_outcome(
                    crate::run_transcript_json_command(endpoint, session_id).await,
                )
            } else {
                super::rendered_outcome(crate::run_transcript_command(endpoint, session_id).await)
            }
        }
        SessionCommand::Interrupt { session_id } => super::rendered_outcome(
            crate::run_interrupt_session_command(context.client.endpoint().to_owned(), session_id)
                .await,
        ),
        SessionCommand::Resume { session_id } => super::rendered_outcome(
            crate::run_resume_session_command(context.client.endpoint().to_owned(), session_id)
                .await,
        ),
        SessionCommand::Events {
            session_id,
            after_sequence_no,
            replay_limit,
            limit,
        } => super::rendered_outcome(
            crate::run_watch_events_command(
                context.client.endpoint().to_owned(),
                session_id,
                after_sequence_no,
                replay_limit,
                limit,
            )
            .await,
        ),
        SessionCommand::Skills { command } => {
            let endpoint = context.client.endpoint().to_owned();
            match command {
                SessionSkillsCommand::Attach {
                    session_id,
                    skill_name,
                    json,
                } => super::rendered_outcome(
                    crate::run_session_skill_attach_command(endpoint, session_id, skill_name, json)
                        .await,
                ),
                SessionSkillsCommand::Detach {
                    session_id,
                    skill_name,
                    json,
                } => super::rendered_outcome(
                    crate::run_session_skill_detach_command(endpoint, session_id, skill_name, json)
                        .await,
                ),
                SessionSkillsCommand::Status { session_id, json } => super::rendered_outcome(
                    crate::run_session_skill_status_command(endpoint, session_id, json).await,
                ),
            }
        }
    }
}
