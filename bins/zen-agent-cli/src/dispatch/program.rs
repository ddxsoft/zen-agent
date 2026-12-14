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
            let data = crate::output::program_runs_json_data(&snapshot);
            let legacy = if json {
                Some(
                    crate::output::format_program_runs_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&data, human, legacy)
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

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn dispatch_local_validate_schema_rejects_with_exit_6_and_details() {
        let dir = tempfile::tempdir().expect("tempdir");
        let toml_path = dir.path().join("programs.toml");
        std::fs::write(
            &toml_path,
            r#"
[programs.anim.subcommands]
"shot generate" = "read"
"#,
        )
        .expect("write programs.toml");
        let schema_path = dir.path().join("schema.json");
        std::fs::write(
            &schema_path,
            r#"{"commands":[{"path":["shot","generate"],"sideEffects":"write"}]}"#,
        )
        .expect("write schema.json");

        let err = dispatch_local(
            dir.path(),
            ProgramCommand::ValidateSchema {
                program_id: "anim".to_owned(),
                schema_file: schema_path,
                json: true,
            },
        )
        .expect_err("schema conflict should fail dispatch_local");

        assert_eq!(err.code, "PROGRAM_SCHEMA_VALIDATION_FAILED");
        assert_eq!(err.category.exit_code(), 6);
        let details = err.details.expect("structured validation details");
        assert_eq!(details["ok"], serde_json::json!(false));
        assert_eq!(
            details["classification_conflicts"][0]["subcommand"],
            "shot generate"
        );
    }

    #[test]
    fn dispatch_local_refresh_digest_succeeds_and_updates_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe_path = dir.path().join("fake-anim.bin");
        let bytes = b"binary-v2";
        std::fs::write(&exe_path, bytes).expect("write exe");
        let expected_sha = format!("sha256:{:x}", Sha256::digest(bytes));

        let toml_path = dir.path().join("programs.toml");
        std::fs::write(
            &toml_path,
            format!(
                "[programs.anim]\nexecutable = {}\nexecutable_sha256 = \"sha256:0000\"\n",
                serde_json::to_string(&exe_path.to_string_lossy().into_owned())
                    .expect("toml string")
            ),
        )
        .expect("write programs.toml");

        let outcome = dispatch_local(
            dir.path(),
            ProgramCommand::RefreshDigest {
                program_id: "anim".to_owned(),
                json: true,
            },
        )
        .expect("refresh digest dispatch should succeed");

        assert_eq!(outcome.payload.data["program_id"], "anim");
        assert_eq!(outcome.payload.data["changed"], serde_json::json!(true));
        assert_eq!(outcome.payload.data["new_sha256"], expected_sha);
    }
}
