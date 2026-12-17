use anyhow::Result;

use crate::args::ProgramCommand;

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) fn route(command: &ProgramCommand) -> DispatchRoute {
    let action = match command {
        ProgramCommand::List { .. } => "list",
        ProgramCommand::Runs { .. } => "runs",
        ProgramCommand::RefreshDigest { .. } => "refresh_digest",
        ProgramCommand::ValidateSchema { .. } => "validate_schema",
        ProgramCommand::Doctor { .. } => "doctor",
    };
    DispatchRoute::new("program", action)
}

pub(crate) async fn dispatch_local(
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
        ProgramCommand::Doctor {
            program_id,
            schema_file,
            json,
        } => {
            let probe = crate::program_ops::ProtectedProgramDoctorSecretProbe;
            let report = crate::program_ops::diagnose_program_in_toml(
                &toml_path,
                &program_id,
                schema_file.as_deref(),
                &probe,
            )
            .await
            .map_err(|err| {
                crate::output::CliError::config(
                    "PROGRAM_DOCTOR_FAILED",
                    zen_agent_client::redact_sensitive(&err.to_string()),
                )
            })?;
            let human = crate::output::format_program_doctor(&report);
            if report.ok {
                let legacy = if json {
                    Some(
                        crate::output::format_program_doctor_json(&report)
                            .map_err(super::map_anyhow_error)?,
                    )
                } else {
                    None
                };
                super::snapshot_outcome(&report, human, legacy)
            } else {
                let details =
                    serde_json::to_value(&report).map_err(|e| super::map_anyhow_error(e.into()))?;
                Err(crate::output::CliError::rejected("PROGRAM_DOCTOR_FAILED", human)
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
        other @ (ProgramCommand::RefreshDigest { .. }
        | ProgramCommand::ValidateSchema { .. }
        | ProgramCommand::Doctor { .. }) => {
            let profile_dir = context
                .profile_dir
                .clone()
                .unwrap_or_else(crate::config::default_profile_dir);
            dispatch_local(&profile_dir, other).await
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

    #[tokio::test]
    async fn dispatch_local_validate_schema_rejects_with_exit_6_and_details() {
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
        .await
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

    #[tokio::test]
    async fn dispatch_local_refresh_digest_succeeds_and_updates_hash() {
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
        .await
        .expect("refresh digest dispatch should succeed");

        assert_eq!(outcome.payload.data["program_id"], "anim");
        assert_eq!(outcome.payload.data["changed"], serde_json::json!(true));
        assert_eq!(outcome.payload.data["new_sha256"], expected_sha);
    }

    fn doctor_fixture(exe: &std::path::Path, config_dir: &std::path::Path, digest: &str) -> String {
        let exe = exe.to_string_lossy().replace('\\', "/");
        let cfg = config_dir.to_string_lossy().replace('\\', "/");
        format!(
            r#"
[programs.anim]
display_name = "Fixture CLI"
executable = "{exe}"
executable_sha256 = "{digest}"
cwd_relative = "."
allowed_origins = ["local_interactive", "acp"]
config_dir = "{cfg}"
timeout_secs = 120
max_output_bytes = 262144
max_stdin_bytes = 65536
max_file_size_bytes = 536870912
prepend_args = ["--json", "--non-interactive"]
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password"]
pass_env_allowlist = ["SSL_CERT_FILE"]
network = ["bff.internal:443"]
read_session_grant_allowed = true
reconcile_subcommand = "pipeline reconcile"
recovery_subcommands = ["pipeline reconcile", "pipeline resume"]
supports_idempotency_key = false
link_schema_version = "fixture.link/v1"
async_allowed = true
default_wait_secs = 30
offload_large_output = true
trusted_session_eligible = true

[programs.anim.env]
FIXTURE_CONFIG_DIR = "{{config_dir}}"

[programs.anim.subcommands]
"pipeline status" = "read"
"pipeline reconcile" = "read"
"pipeline resume" = "write"
"shot generate" = "read"

[programs.anim.contract]
envelope_mode = "json_envelope"
schema_version_pointer = "/schemaVersion"
expected_schema_prefix = "animation.cli."
status_pointer = "/status"
data_pointer = "/data"
blocker_pointer = "/firstBlocker"
error_pointer = "/error"
next_actions_pointer = "/nextActions"
"#
        )
    }

    #[tokio::test]
    async fn dispatch_local_doctor_reports_ready_for_valid_program_with_cjk_space_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path().join("中文 路径");
        let config_dir = base.join("config_dir");
        std::fs::create_dir_all(&config_dir).expect("config_dir");
        let exe_path = base.join("fake-anim.bin");
        let bytes = b"fake-anim-binary-v1";
        std::fs::write(&exe_path, bytes).expect("write exe");
        let digest = format!("sha256:{:x}", Sha256::digest(bytes));
        let toml_path = dir.path().join("programs.toml");
        std::fs::write(
            &toml_path,
            doctor_fixture(&exe_path, &config_dir, &digest),
        )
        .expect("write programs.toml");

        let outcome = dispatch_local(
            dir.path(),
            ProgramCommand::Doctor {
                program_id: "anim".to_owned(),
                schema_file: None,
                json: true,
            },
        )
        .await
        .expect("doctor should succeed for a valid program");

        let data = &outcome.payload.data;
        assert_eq!(data["program_id"], "anim");
        assert_eq!(data["ok"], serde_json::json!(true));
        for name in ["config", "executable_path", "executable_digest", "config_dir"] {
            let check = data["checks"]
                .as_array()
                .expect("checks array")
                .iter()
                .find(|check| check["name"] == name)
                .unwrap_or_else(|| panic!("check {name} present"));
            assert_eq!(check["status"], "pass", "check {name}: {check}");
        }
    }

    #[tokio::test]
    async fn dispatch_local_doctor_reports_digest_drift_and_schema_conflict_without_leaking_secrets()
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_dir = dir.path().join("config_dir");
        std::fs::create_dir_all(&config_dir).expect("config_dir");
        let exe_path = dir.path().join("fake-anim.bin");
        let original = b"fake-anim-binary-v1";
        std::fs::write(&exe_path, original).expect("write exe");
        let digest = format!("sha256:{:x}", Sha256::digest(original));
        std::fs::write(&exe_path, b"fake-anim-binary-v2-drifted").expect("drift exe");
        let toml_path = dir.path().join("programs.toml");
        let fixture = doctor_fixture(&exe_path, &config_dir, &digest).replace(
            "FIXTURE_CONFIG_DIR = \"{config_dir}\"",
            "FIXTURE_MODE = \"SENTINEL_SECRET_CONFIG_VALUE_DO_NOT_LEAK\"",
        );
        std::fs::write(&toml_path, fixture).expect("write programs.toml");
        let schema_path = dir.path().join("schema.json");
        std::fs::write(
            &schema_path,
            r#"{"commands":[{"path":["shot","generate"],"sideEffects":"write"},{"path":["pipeline","status"],"sideEffects":"read"},{"path":["pipeline","reconcile"],"sideEffects":"read"},{"path":["pipeline","resume"],"sideEffects":"write"}]}"#,
        )
        .expect("write schema.json");

        let err = dispatch_local(
            dir.path(),
            ProgramCommand::Doctor {
                program_id: "anim".to_owned(),
                schema_file: Some(schema_path),
                json: true,
            },
        )
        .await
        .expect_err("doctor should fail on digest drift and schema conflict");

        assert_eq!(err.code, "PROGRAM_DOCTOR_FAILED");
        assert_eq!(err.category.exit_code(), 6);
        let details = err.details.expect("doctor details");
        let rendered = details.to_string();
        assert!(
            rendered.contains("refresh-digest"),
            "details should suggest refresh-digest: {rendered}"
        );
        assert!(
            rendered.contains("PROGRAM_SCHEMA_VALIDATION_FAILED"),
            "details should include schema conflict code: {rendered}"
        );
        assert!(
            !rendered.contains("SENTINEL_SECRET_CONFIG_VALUE_DO_NOT_LEAK"),
            "doctor report leaked an env value: {rendered}"
        );
        let checks = details["checks"].as_array().expect("checks array");
        let digest_check = checks
            .iter()
            .find(|check| check["name"] == "executable_digest")
            .expect("executable_digest check");
        assert_eq!(digest_check["status"], "fail");
        let schema_check = checks
            .iter()
            .find(|check| check["name"] == "schema")
            .expect("schema check");
        assert_eq!(schema_check["status"], "fail");
    }

    #[tokio::test]
    async fn dispatch_local_doctor_sanitizes_malformed_toml_without_leaking_config_body() {
        let dir = tempfile::tempdir().expect("tempdir");
        let toml_path = dir.path().join("programs.toml");
        std::fs::write(
            &toml_path,
            "[programs.anim]\nexecutable = \"/bin/true\"\nFIXTURE_MODE = \"SENTINEL_SECRET_CONFIG_BODY_DO_NOT_LEAK\n",
        )
        .expect("write malformed programs.toml");
        let err = dispatch_local(
            dir.path(),
            ProgramCommand::Doctor {
                program_id: "anim".to_owned(),
                schema_file: None,
                json: true,
            },
        )
        .await
        .expect_err("malformed TOML should fail doctor");
        assert_eq!(err.code, "PROGRAM_DOCTOR_FAILED");
        let rendered = format!(
            "{} {}",
            err.message,
            err.details
                .as_ref()
                .map(serde_json::Value::to_string)
                .unwrap_or_default()
        );
        assert!(
            !rendered.contains("SENTINEL_SECRET_CONFIG_BODY_DO_NOT_LEAK"),
            "doctor leaked malformed TOML source body: {rendered}"
        );

        let schema_path = dir.path().join("schema.json");
        std::fs::write(
            &schema_path,
            r#"{"commands":[{"path":["doctor"],"sideEffects":"none"}]}"#,
        )
        .expect("schema");
        let schema_err = dispatch_local(
            dir.path(),
            ProgramCommand::ValidateSchema {
                program_id: "anim".to_owned(),
                schema_file: schema_path,
                json: true,
            },
        )
        .await
        .expect_err("malformed TOML should fail schema validation");
        let schema_rendered = format!(
            "{} {}",
            schema_err.message,
            schema_err
                .details
                .as_ref()
                .map(serde_json::Value::to_string)
                .unwrap_or_default()
        );
        assert!(
            !schema_rendered.contains("SENTINEL_SECRET_CONFIG_BODY_DO_NOT_LEAK"),
            "schema validation leaked malformed TOML source body: {schema_rendered}"
        );
    }

    #[tokio::test]
    async fn animation_doctor_checks_recovery_coverage_and_classification() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("anim.bin");
        let bytes = b"fake-anim-binary-v1";
        std::fs::write(&exe, bytes)?;
        let digest = format!("sha256:{:x}", Sha256::digest(bytes));
        let toml_path = dir.path().join("programs.toml");
        let schema_path = dir.path().join("schema.json");
        let fixture = doctor_fixture(&exe, dir.path(), &digest);

        for class in [None, Some("read"), Some("write")] {
            let config = match class {
                Some(class) => fixture.replace(
                    "\"pipeline resume\" = \"write\"",
                    &format!("\"pipeline resume\" = \"write\"\n\"pipeline recover\" = \"{class}\""),
                ),
                None => fixture.clone(),
            };
            std::fs::write(&toml_path, config)?;
            std::fs::write(
                &schema_path,
                serde_json::to_vec(&serde_json::json!({"commands": [
                    {"name": "pipeline status", "classification": "read"},
                    {"name": "pipeline reconcile", "classification": "read"},
                    {"name": "pipeline resume", "classification": "write"},
                    {"name": "pipeline recover", "classification": class.unwrap_or("write")},
                    {"name": "shot generate", "classification": "read"}
                ]}))?,
            )?;
            let report = crate::program_ops::diagnose_program_in_toml(
                &toml_path, "anim", Some(&schema_path), &FailingSecretProbe,
            ).await?;
            let check = report.checks.iter().find(|check| check.name == "schema").expect("schema check");
            match class {
                None => assert!(check.message.contains("programs.toml: missing pipeline recover")),
                Some("read") => assert!(check.message.contains("pipeline recover must be write")),
                Some(_) => assert_eq!(check.status, "pass"),
            }
        }
        Ok(())
    }

    struct FailingSecretProbe;

    #[async_trait::async_trait]
    impl crate::program_ops::ProgramDoctorSecretProbe for FailingSecretProbe {
        async fn secret_available(&self, _secret_ref: &str) -> Result<bool> {
            Err(anyhow::anyhow!("backend error with SENTINEL_SECRET_VALUE"))
        }
    }

    #[tokio::test]
    async fn doctor_does_not_probe_or_report_unvalidated_credential_values() -> Result<()> {
        struct UnexpectedProbe;
        #[async_trait::async_trait]
        impl crate::program_ops::ProgramDoctorSecretProbe for UnexpectedProbe {
            async fn secret_available(&self, _: &str) -> Result<bool> {
                panic!("configuration did not pass validation");
            }
        }

        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("anim.bin");
        let toml_path = dir.path().join("programs.toml");
        let invalid_ref = "Invalid!Fixture";
        let bytes = b"fake-anim-binary-v1";
        std::fs::write(&exe, bytes)?;
        let digest = format!("sha256:{:x}", Sha256::digest(bytes));
        std::fs::write(
            &toml_path,
            format!(
                "{}\n[programs.anim.secret_env]\nFIXTURE_TOKEN = \"{invalid_ref}\"\n",
                doctor_fixture(&exe, dir.path(), &digest),
            ),
        )?;
        let report = crate::program_ops::diagnose_program_in_toml(
            &toml_path, "anim", None, &UnexpectedProbe,
        ).await?;
        assert!(!report.ok);
        let rendered = serde_json::to_string(&report)?;
        assert!(rendered.contains("program.config.secret_ref_invalid"));
        assert!(!rendered.contains(invalid_ref));
        Ok(())
    }

    #[tokio::test]
    async fn doctor_reports_secret_probe_failure_without_leaking_values() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config_dir = dir.path().join("config_dir");
        std::fs::create_dir_all(&config_dir)?;
        let exe_path = dir.path().join("fake-anim.bin");
        let bytes = b"fake-anim-binary-v1";
        std::fs::write(&exe_path, bytes)?;
        let digest = format!("sha256:{:x}", Sha256::digest(bytes));
        let toml_path = dir.path().join("programs.toml");
        let fixture = format!(
            "{}\n[programs.anim.secret_env]\nFIXTURE_TOKEN = \"fixture.token\"\n",
            doctor_fixture(&exe_path, &config_dir, &digest)
        );
        std::fs::write(&toml_path, fixture)?;

        let report = crate::program_ops::diagnose_program_in_toml(
            &toml_path,
            "anim",
            None,
            &FailingSecretProbe,
        )
        .await?;
        assert!(!report.ok);
        let secret_check = report
            .checks
            .iter()
            .find(|check| check.name == "secret_env")
            .expect("secret_env check");
        assert_eq!(secret_check.status, "fail");
        assert!(secret_check
            .message
            .contains("protected credential backend unavailable"));
        assert!(secret_check.message.contains("fixture.token"));
        let rendered = serde_json::to_string(&report)?;
        assert!(!rendered.contains("SENTINEL_SECRET_VALUE"));
        assert!(!rendered.contains("backend error"));
        Ok(())
    }
}
