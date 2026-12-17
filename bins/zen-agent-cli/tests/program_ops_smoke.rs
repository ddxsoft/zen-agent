use std::fs;
use std::path::PathBuf;

use clap::Parser;
use sha2::{Digest, Sha256};
use zen_agent_cli::args::{into_canonical, CanonicalCommand, Cli, ProgramCommand};
use zen_agent_cli::client::{ProgramRunListSnapshot, ProgramRunSummarySnapshot};
use zen_agent_cli::dispatch::{route_command, CommandOutcome, CommandPayload, DispatchRoute};
use zen_agent_cli::output::{
    encode_result, format_program_digest_refresh, format_program_runs, format_program_runs_json,
    format_program_schema_validation, program_runs_json_data,
};
use zen_agent_cli::program_ops::{refresh_program_digest_in_toml, validate_program_against_schema};

fn sha256_prefixed(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{:x}", hasher.finalize())
}

fn toml_string(value: &str) -> String {
    serde_json::to_string(value).expect("TOML string literal")
}

#[test]
fn cli_parses_program_runs_refresh_digest_and_validate_schema_and_routes() {
    let runs_cli = Cli::try_parse_from([
        "zen",
        "program",
        "runs",
        "--json",
        "--intent",
        "intent_31",
        "--program",
        "anim",
        "--limit",
        "10",
    ])
    .expect("zen program runs should parse");
    let runs_cmd = into_canonical(runs_cli.command.expect("command"));
    assert_eq!(
        route_command(&runs_cmd),
        Some(DispatchRoute::new("program", "runs"))
    );
    match runs_cmd {
        CanonicalCommand::Program(ProgramCommand::Runs {
            json,
            intent,
            program,
            limit,
            ..
        }) => {
            assert!(json);
            assert_eq!(intent.as_deref(), Some("intent_31"));
            assert_eq!(program.as_deref(), Some("anim"));
            assert_eq!(limit, 10);
        }
        other => panic!("unexpected canonical command: {other:?}"),
    }

    let refresh_cli = Cli::try_parse_from(["zen", "program", "refresh-digest", "anim"])
        .expect("zen program refresh-digest should parse");
    let refresh_cmd = into_canonical(refresh_cli.command.expect("command"));
    assert_eq!(
        route_command(&refresh_cmd),
        Some(DispatchRoute::new("program", "refresh_digest"))
    );
    match refresh_cmd {
        CanonicalCommand::Program(ProgramCommand::RefreshDigest { program_id, json }) => {
            assert_eq!(program_id, "anim");
            assert!(!json);
        }
        other => panic!("unexpected canonical command: {other:?}"),
    }

    let validate_cli = Cli::try_parse_from([
        "zen",
        "program",
        "validate-schema",
        "anim",
        "--schema-file",
        "schema.json",
    ])
    .expect("zen program validate-schema should parse");
    let validate_cmd = into_canonical(validate_cli.command.expect("command"));
    assert_eq!(
        route_command(&validate_cmd),
        Some(DispatchRoute::new("program", "validate_schema"))
    );
    assert!(
        Cli::try_parse_from(["zen", "program", "runs", "--limit", "201"]).is_err(),
        "--limit above SQLite MAX_LIST_LIMIT (200) must be rejected"
    );
    match validate_cmd {
        CanonicalCommand::Program(ProgramCommand::ValidateSchema {
            program_id,
            schema_file,
            json,
        }) => {
            assert_eq!(program_id, "anim");
            assert_eq!(schema_file, PathBuf::from("schema.json"));
            assert!(!json);
        }
        other => panic!("unexpected canonical command: {other:?}"),
    }
}

#[test]
fn refresh_program_digest_atomically_updates_hash_and_rejects_unregistered_or_symlink() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    let exe_path = bin_dir.join(if cfg!(windows) { "anim.exe" } else { "anim" });
    let v1_bytes = b"anim-binary-v1";
    let v2_bytes = b"anim-binary-v2-upgraded";
    fs::write(&exe_path, v1_bytes).expect("write v1");
    let old_digest = sha256_prefixed(v1_bytes);
    let expected_new_digest = sha256_prefixed(v2_bytes);

    let exe_lit = toml_string(&exe_path.to_string_lossy());
    let toml_path = dir.path().join("programs.toml");
    fs::write(
        &toml_path,
        format!(
            r#"
[programs.anim]
display_name = "Animation CLI"
executable = {exe_lit}
executable_sha256 = "{old_digest}"
cwd_relative = "."
allowed_origins = ["local_interactive"]
timeout_secs = 30
max_output_bytes = 65536
max_stdin_bytes = 4096
prepend_args = ["--json"]

[programs.anim.subcommands]
"pipeline status" = "read"
"shot generate" = "write"
"#
        ),
    )
    .expect("write programs.toml");

    // Mutate the executable, then refresh the pinned digest.
    fs::write(&exe_path, v2_bytes).expect("write v2");
    let report =
        refresh_program_digest_in_toml(&toml_path, "anim").expect("refresh digest succeeds");
    assert!(report.changed);
    assert_eq!(report.old_sha256, old_digest);
    assert_eq!(report.new_sha256, expected_new_digest);
    assert!(format_program_digest_refresh(&report).contains("Restart zen-personal"));

    // Verify TOML round-trips with updated hash and zero loss of unrelated fields.
    let updated_raw = fs::read_to_string(&toml_path).expect("read updated programs.toml");
    let parsed: toml::Table = updated_raw.parse().expect("valid updated toml");
    let anim = parsed["programs"]["anim"].as_table().expect("anim table");
    assert_eq!(
        anim["executable_sha256"].as_str(),
        Some(expected_new_digest.as_str())
    );
    assert_eq!(anim["display_name"].as_str(), Some("Animation CLI"));
    assert_eq!(anim["timeout_secs"].as_integer(), Some(30));
    assert_eq!(anim["subcommands"]["shot generate"].as_str(), Some("write"));

    // Unregistered program_id fails closed.
    assert!(
        refresh_program_digest_in_toml(&toml_path, "unknown-prog").is_err(),
        "unregistered program_id must fail"
    );

    // Symlink executable (where OS permits creating symlinks) must fail closed.
    let link_exe = bin_dir.join("anim-link");
    #[cfg(unix)]
    let symlink_created = std::os::unix::fs::symlink(&exe_path, &link_exe).is_ok();
    #[cfg(windows)]
    let symlink_created = std::os::windows::fs::symlink_file(&exe_path, &link_exe).is_ok();
    if symlink_created {
        let link_lit = toml_string(&link_exe.to_string_lossy());
        let link_toml = dir.path().join("programs-symlink.toml");
        fs::write(
            &link_toml,
            format!(
                "[programs.anim]\nexecutable = {link_lit}\nexecutable_sha256 = \"{old_digest}\"\n"
            ),
        )
        .expect("write symlink toml");
        assert!(
            refresh_program_digest_in_toml(&link_toml, "anim").is_err(),
            "symlink executable must be rejected"
        );
    }
}

#[test]
fn validate_program_against_schema_detects_classification_conflict_and_passes_valid_config() {
    let dir = tempfile::tempdir().expect("tempdir");
    let schema_path = dir.path().join("command-schema.json");
    fs::write(
        &schema_path,
        serde_json::json!({
            "commands": [
                {"path": ["pipeline", "status"], "sideEffects": "none"},
                {"path": ["pipeline", "reconcile"], "readOnly": true},
                {"path": ["operation", "reconcile"], "sideEffects": "write"},
                {"name": "shot generate", "mutating": true},
                {"path": "project inspect", "classification": "read"}
            ]
        })
        .to_string(),
    )
    .expect("write schema json");

    let bad_toml = dir.path().join("programs-bad.toml");
    fs::write(
        &bad_toml,
        r#"
[programs.anim.subcommands]
"pipeline status" = "read"
"operation reconcile" = "read"
"shot generate" = "write"
"ghost missing" = "read"
"#,
    )
    .expect("write bad toml");
    let conflict_report = validate_program_against_schema(&bad_toml, "anim", &schema_path)
        .expect("validation report builds");
    assert!(!conflict_report.ok);
    assert_eq!(conflict_report.classification_conflicts.len(), 1);
    assert_eq!(
        conflict_report.classification_conflicts[0].subcommand,
        "operation reconcile"
    );
    assert_eq!(
        conflict_report.classification_conflicts[0].configured,
        "read"
    );
    assert_eq!(
        conflict_report.classification_conflicts[0].schema_expected,
        "write"
    );
    assert_eq!(conflict_report.missing_in_schema, vec!["ghost missing"]);
    assert_eq!(
        conflict_report.extra_in_schema,
        vec!["pipeline reconcile", "project inspect"]
    );
    let human_bad = format_program_schema_validation(&conflict_report);
    assert!(human_bad.contains("classification_conflict: subcommand=operation reconcile"));

    let good_toml = dir.path().join("programs-good.toml");
    fs::write(
        &good_toml,
        r#"
[programs.anim.subcommands]
"pipeline status" = "read"
"pipeline reconcile" = "read"
"operation reconcile" = "write"
"shot generate" = "write"
"project inspect" = "read"
"#,
    )
    .expect("write good toml");
    let ok_report = validate_program_against_schema(&good_toml, "anim", &schema_path)
        .expect("valid schema report");
    assert!(ok_report.ok);
    assert!(ok_report.classification_conflicts.is_empty());
    assert!(ok_report.missing_in_schema.is_empty());
    assert!(ok_report.extra_in_schema.is_empty());

    let dup_toml = dir.path().join("programs-dup.toml");
    fs::write(
        &dup_toml,
        r#"
[programs.anim.subcommands]
"shot generate" = "read"
"shot   generate" = "write"
"#,
    )
    .expect("write dup toml");
    let dup_toml_err = validate_program_against_schema(&dup_toml, "anim", &schema_path)
        .expect_err("duplicate normalized subcommands in TOML must fail");
    assert!(dup_toml_err.to_string().contains("duplicate"));

    let dup_schema = dir.path().join("schema-dup.json");
    fs::write(
        &dup_schema,
        r#"{"commands":[
            {"path":["shot","generate"],"sideEffects":"write"},
            {"path":["shot","generate"],"sideEffects":"read"}
        ]}"#,
    )
    .expect("write dup schema");
    let dup_schema_err = validate_program_against_schema(&good_toml, "anim", &dup_schema)
        .expect_err("duplicate schema subcommands must fail");
    assert!(dup_schema_err.to_string().contains("duplicate"));
}

#[test]
fn validate_program_against_schema_accepts_command_path_and_single_side_effect_shape() {
    let dir = tempfile::tempdir().expect("tempdir");
    let schema_path = dir.path().join("command-schema.json");
    fs::write(
        &schema_path,
        serde_json::json!({
            "commands": [
                {"commandPath": "doctor", "sideEffect": "read"},
                {"commandPath": "operation reconcile", "sideEffect": "read"},
                {"commandPath": "pipeline recover", "sideEffect": "commit"},
                {"commandPath": "workspace push --preview", "sideEffect": "preview"},
                {"commandPath": "workspace push --plan", "sideEffect": "commit"}
            ]
        })
        .to_string(),
    )
    .expect("write schema json");
    let toml_path = dir.path().join("programs.toml");
    fs::write(
        &toml_path,
        r#"
[programs.anim.subcommands]
"doctor" = "read"
"operation reconcile" = "write"
"pipeline recover" = "write"
"#,
    )
    .expect("write toml");
    let report = validate_program_against_schema(&toml_path, "anim", &schema_path)
        .expect("real schema shape parses");
    assert!(report.ok, "{report:?}");
    assert!(report.extra_in_schema.is_empty(), "{report:?}");
    assert!(report.missing_in_schema.is_empty(), "{report:?}");
    assert!(report.classification_conflicts.is_empty(), "{report:?}");
}

#[test]
fn format_program_runs_json_outputs_required_fields_and_redacts_secrets() {
    let sentinel = "sk-live-secret-token-should-never-appear-9999";
    let snapshot = ProgramRunListSnapshot {
        runs: vec![ProgramRunSummarySnapshot {
            run_id: "run_31".to_owned(),
            workspace_id: "ws-1".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            program_id: "anim".to_owned(),
            registry_digest: "sha256:reg".to_owned(),
            subcommand: "pipeline reconcile".to_owned(),
            classification: "read".to_owned(),
            argv: vec![
                "anim".to_owned(),
                "--json".to_owned(),
                "pipeline".to_owned(),
                "reconcile".to_owned(),
                format!("--note={sentinel}"),
            ],
            argv_digest: "sha256:argv".to_owned(),
            intent_id: "intent_31".to_owned(),
            recovery_of: Some("run_unknown_30".to_owned()),
            state: "FINISHED".to_owned(),
            outcome: Some("succeeded".to_owned()),
            exit_code: Some(0),
            elapsed_ms: Some(42),
            link_json: Some(
                serde_json::json!({
                    "schemaVersion": "animation.zen.link/v1",
                    "intentId": "intent_31",
                    "lastObservation": "succeeded",
                    "lastRecoveryRunId": "run_31",
                    "apiKey": sentinel
                })
                .to_string(),
            ),
            handle_id: Some("handle_async_31".to_owned()),
            artifact_refs_json: Some(
                serde_json::json!({
                    "artifact_id": "run_31",
                    "stdout_path": "program-outputs/run_31.stdout",
                    "stderr_path": "program-outputs/run_31.stderr",
                    "stdout_bytes": 120_000,
                    "stderr_bytes": 512,
                    "redacted_secret_count": 1,
                    "artifact_truncated": false
                })
                .to_string(),
            ),
            started_at: "2026-12-14T00:00:00Z".to_owned(),
            finished_at: Some("2026-12-14T00:00:01Z".to_owned()),
        }],
    };

    let json_text = format_program_runs_json(&snapshot).expect("format runs json");
    assert!(!json_text.contains(sentinel));
    let parsed: serde_json::Value = serde_json::from_str(&json_text).expect("valid json");
    assert_eq!(parsed["ok"], serde_json::json!(true));
    let run = &parsed["data"]["runs"][0];
    assert_eq!(run["run_id"], "run_31");
    assert_eq!(run["intent_id"], "intent_31");
    assert_eq!(run["recovery_of"], "run_unknown_30");
    assert_eq!(run["state"], "FINISHED");
    assert_eq!(run["outcome"], "succeeded");
    assert_eq!(run["link"]["lastRecoveryRunId"], "run_31");

    let human = format_program_runs(&snapshot);
    assert!(human.contains("run_31"));
    assert!(human.contains("intent=intent_31"));
    assert!(human.contains("recovery_of=run_unknown_30"));
    assert!(human.contains("handle=handle_async_31"));

    let data = program_runs_json_data(&snapshot);
    let encoded = encode_result(&Ok(CommandOutcome::success(CommandPayload::text(
        data, human,
    ))))
    .expect("encode runs outcome");
    let encoded_text = String::from_utf8(encoded).expect("utf8 json");
    assert!(!encoded_text.contains(sentinel));
    let encoded_json: serde_json::Value =
        serde_json::from_str(&encoded_text).expect("valid encoded json");
    let encoded_run = &encoded_json["data"]["runs"][0];
    assert!(encoded_run.get("link_json").is_none());
    assert!(encoded_run.get("artifact_refs_json").is_none());
    assert_eq!(encoded_run["link"]["lastRecoveryRunId"], "run_31");
    assert_eq!(encoded_run["handle_id"], "handle_async_31");
    assert_eq!(encoded_run["artifact_refs"]["artifact_id"], "run_31");
}
