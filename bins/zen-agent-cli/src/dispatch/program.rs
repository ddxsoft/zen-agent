use anyhow::Result;

use crate::args::ProgramCommand;

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) fn route(command: &ProgramCommand) -> DispatchRoute {
    let action = match command {
        ProgramCommand::List { .. } => "list",
        ProgramCommand::Runs { .. } => "runs",
        ProgramCommand::RefreshDigest { .. } => "refresh_digest",
        ProgramCommand::ValidateSchema { .. } => "validate_schema",
    };
    DispatchRoute::new("program", action)
}

pub(crate) fn dispatch_local(
    profile_dir: &std::path::Path,
    command: ProgramCommand,
) -> CommandResult {
    let toml_path = profile_dir.join("programs.toml");
    match command {
        ProgramCommand::RefreshDigest { program_id, json } => {
            let report = crate::program_ops::refresh_program_digest_in_toml(&toml_path, &program_id)
                .map_err(|err| {
                    crate::output::CliError::config(
                        "PROGRAM_DIGEST_REFRESH_FAILED",
                        zen_agent_client::redact_sensitive(&err.to_string()),
                    )
                })?;
            let human = crate::output::format_program_digest_refresh(&report);
            let legacy = if json {
                Some(
                    crate::output::format_program_digest_refresh_json(&report)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&report, human, legacy)
        }
        ProgramCommand::ValidateSchema {
            program_id,
            schema_file,
            json: _,
        } => {
            let report = crate::program_ops::validate_program_against_schema(
                &toml_path,
                &program_id,
                &schema_file,
            )
            .map_err(|err| {
                crate::output::CliError::config(
                    "PROGRAM_SCHEMA_LOAD_FAILED",
                    zen_agent_client::redact_sensitive(&err.to_string()),
                )
            })?;
            if report.ok {
                let human = crate::output::format_program_schema_validation(&report);
                Ok(CommandOutcome::success(CommandPayload::text(
                    serde_json::to_value(&report).map_err(|e| super::map_anyhow_error(e.into()))?,
                    human,
                )))
            } else {
                let details =
                    serde_json::to_value(&report).map_err(|e| super::map_anyhow_error(e.into()))?;
                Err(crate::output::CliError::rejected(
                    "PROGRAM_SCHEMA_VALIDATION_FAILED",
                    crate::output::format_program_schema_validation(&report),
                )
                .with_details(details))
            }
        }
        ProgramCommand::List { .. } | ProgramCommand::Runs { .. } => {
            unreachable!("dispatch_local only handles offline program config operations")
        }
    }
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: ProgramCommand,
) -> CommandResult {
    match command {
        ProgramCommand::List { json } => {
            let snapshot = crate::client::list_programs(context.client.endpoint().to_owned())
                .await
                .map_err(|e| crate::output::CliError::from_client(&e))?;
            let human = crate::output::format_program_list(&snapshot);
            let legacy = if json {
                Some(
                    crate::output::format_program_list_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, human, legacy)
        }
        ProgramCommand::Runs {
            json,
            workspace,
            session,
            intent,
            program,
            limit,
        } => {
            let snapshot = crate::client::list_program_runs(
                context.client.endpoint().to_owned(),
                crate::client::ProgramRunListQuery {
                    workspace_id: workspace,
                    session_id: session,
                    program_id: program,
                    intent_id: intent,
                    limit: Some(limit),
                },
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            let human = crate::output::format_program_runs(&snapshot);
            let legacy = if json {
                Some(
                    crate::output::format_program_runs_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, human, legacy)
        }
        other @ (ProgramCommand::RefreshDigest { .. } | ProgramCommand::ValidateSchema { .. }) => {
            dispatch_local(&crate::config::default_profile_dir(), other)
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: ProgramCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}
