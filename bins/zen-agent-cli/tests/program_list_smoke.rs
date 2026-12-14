use clap::Parser;
use zen_agent_cli::args::{into_canonical, CanonicalCommand, Cli, ProgramCommand};
use zen_agent_cli::client::{
    ApprovalRequestSnapshot, FixedProgramApprovalPresentationSnapshot, ProgramDiagnosticSnapshot,
    ProgramListSnapshot, ProgramSummarySnapshot, SandboxApprovalProtocolSnapshot,
    TypedApprovalSummarySnapshot,
};
use zen_agent_cli::dispatch::{route_command, DispatchRoute};
use zen_agent_cli::output::{format_program_list, format_program_list_json};
use zen_agent_presentation::{project_approval, PresentationBlock, ProjectionSession};

#[test]
fn cli_parses_zen_program_list_json_and_routes() {
    let cli = Cli::try_parse_from(["zen", "program", "list", "--json"])
        .expect("zen program list --json should parse");
    let canonical = into_canonical(cli.command.expect("subcommand present"));
    assert_eq!(
        route_command(&canonical),
        Some(DispatchRoute::new("program", "list"))
    );
    match canonical {
        CanonicalCommand::Program(ProgramCommand::List { json }) => assert!(json),
        other => panic!("unexpected canonical command: {other:?}"),
    }
}

#[test]
fn program_list_json_formatting_includes_metadata_without_secret_values() {
    let snapshot = ProgramListSnapshot {
        registry_digest: "sha256:registry123".to_owned(),
        programs: vec![ProgramSummarySnapshot {
            program_id: "anim".to_owned(),
            display_name: "Animation CLI".to_owned(),
            executable_path: "/usr/local/bin/anim".to_owned(),
            executable_sha256: "sha256:exe123".to_owned(),
            working_dir_mode: ".".to_owned(),
            network_mode: "none".to_owned(),
            write_enabled: false,
            read_session_grant_allowed: true,
            read_subcommands: vec!["pipeline status".to_owned(), "doctor".to_owned()],
            write_subcommands: vec!["shot generate".to_owned()],
            env_names: vec!["ANIMATION_ENV".to_owned()],
            secret_names: vec!["ANIMATION_TOKEN".to_owned()],
            envelope_mode: "json_envelope".to_owned(),
            max_timeout_secs: 60,
            prepend_args: vec!["--json".to_owned()],
            pass_env_allowlist: vec!["HTTPS_PROXY".to_owned()],
            max_file_size_bytes: 256 * 1024 * 1024,
        }],
        diagnostics: vec![ProgramDiagnosticSnapshot {
            program_id: None,
            reason_code: "program.config.ok".to_owned(),
            message: "loaded".to_owned(),
        }],
    };

    let json_text = format_program_list_json(&snapshot).expect("format json");
    let parsed: serde_json::Value = serde_json::from_str(&json_text).expect("valid json");
    assert_eq!(parsed["ok"], serde_json::json!(true));
    assert_eq!(parsed["data"]["registry_digest"], "sha256:registry123");
    assert_eq!(parsed["data"]["programs"][0]["program_id"], "anim");
    assert_eq!(
        parsed["data"]["programs"][0]["env_names"],
        serde_json::json!(["ANIMATION_ENV"])
    );
    assert_eq!(
        parsed["data"]["programs"][0]["secret_names"],
        serde_json::json!(["ANIMATION_TOKEN"])
    );
    assert_eq!(
        parsed["data"]["programs"][0]["prepend_args"],
        serde_json::json!(["--json"])
    );
    assert_eq!(
        parsed["data"]["programs"][0]["pass_env_allowlist"],
        serde_json::json!(["HTTPS_PROXY"])
    );
    assert_eq!(
        parsed["data"]["programs"][0]["max_file_size_bytes"],
        serde_json::json!(256 * 1024 * 1024)
    );
    assert_eq!(parsed["data"]["programs"][0]["write_enabled"], false);
    assert_eq!(
        parsed["data"]["diagnostics"][0]["reason_code"],
        "program.config.ok"
    );

    let human = format_program_list(&snapshot);
    assert!(human.contains("anim (Animation CLI)"));
    assert!(human.contains("ANIMATION_TOKEN"));
}

#[test]
fn fixed_program_approval_snapshot_includes_isolation_and_no_secret_plaintext() {
    let mut session = ProjectionSession::new("fixed-program-cli-test");
    let snapshot = ApprovalRequestSnapshot {
        approval_request_id: "req-cli-1".to_owned(),
        task_id: "task-cli-1".to_owned(),
        approval_state: "pending".to_owned(),
        requested_action: "native.program.run:anim:read".to_owned(),
        reason: "sandbox.fixed_program.read".to_owned(),
        resolution_note: String::new(),
        command: None,
        path: None,
        workspace_root: Some("/workspace".to_owned()),
        authorization_root: Some("/workspace".to_owned()),
        working_directory: Some("/workspace".to_owned()),
        sandbox_profile_name: "windows_native".to_owned(),
        estimated_tool_units: 1,
        risk_reason: "read,process_execute".to_owned(),
        pattern_key: String::new(),
        operator_explanation: String::new(),
        remembered_decision_state: String::new(),
        sandbox_approval: Some(SandboxApprovalProtocolSnapshot {
            execution_summary: Some(TypedApprovalSummarySnapshot {
                safe_action: "native.program.run:anim:read".to_owned(),
                target: "bound sandbox operation".to_owned(),
                workspace_id: "ws-1".to_owned(),
                operation_family: "fixed_program".to_owned(),
                risks: vec!["read".to_owned(), "process_execute".to_owned()],
                policy_revision: "v0.30.0-fixed-program-readonly-v1".to_owned(),
                backend: "windows_native".to_owned(),
                bounded_attestation: "sha256:plan".to_owned(),
                resource_identity_changed: false,
                mounts: Vec::new(),
                network_mode: "none".to_owned(),
                environment_policy: None,
                resource_ceilings: None,
                expires_at: "2030-01-01T00:00:00Z".to_owned(),
                execution_state: "pending".to_owned(),
                breaker_state: "closed".to_owned(),
                fixed_program: Some(FixedProgramApprovalPresentationSnapshot {
                    program_id: "anim".to_owned(),
                    display_name: "Animation CLI".to_owned(),
                    subcommand: "pipeline status".to_owned(),
                    classification: "read".to_owned(),
                    argv: vec![
                        "anim".to_owned(),
                        "--json".to_owned(),
                        "pipeline".to_owned(),
                        "status".to_owned(),
                    ],
                    cwd: "/workspace".to_owned(),
                    env_names: vec!["ANIMATION_ENV".to_owned()],
                    secret_names: vec!["ANIMATION_TOKEN".to_owned()],
                    network: "none".to_owned(),
                    isolation: "host native, no network namespace".to_owned(),
                    timeout_secs: 60,
                    registry_digest: "sha256:registry123".to_owned(),
                    intent_id: None,
                    recovery_of: None,
                    prior_unknown_run_id: None,
                    prior_unknown_started_at: None,
                    idempotency_key_prefix: None,
                }),
            }),
            reusable_scope_summary: None,
            legal_scopes: Vec::new(),
            requested_scope: zen_agent_cli::client::ApprovalScopeSnapshot::Once,
            effective_scope: zen_agent_cli::client::ApprovalScopeSnapshot::Unspecified,
            origin: "local_interactive".to_owned(),
            sandbox_readiness: None,
        }),
    };

    let doc = project_approval(&snapshot, &mut session);
    let PresentationBlock::Approval(block) = &doc.blocks[0] else {
        panic!("expected approval block");
    };
    assert!(block
        .fields
        .iter()
        .any(|f| f.key == "isolation" && f.value == "host native, no network namespace"));
    assert!(block
        .fields
        .iter()
        .any(|f| f.key == "secret_names" && f.value == "ANIMATION_TOKEN"));
}
