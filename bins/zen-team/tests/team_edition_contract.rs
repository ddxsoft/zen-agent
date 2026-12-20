use std::fs;
use std::process::Command;
use zen_agent_core::{AuthMode, AuthProfileConfig};
use zen_agent_service::config::{self, ResolvedChatModelConfig, ResolvedServiceConfig};

fn base_service_config(auth: Option<AuthProfileConfig>) -> ResolvedServiceConfig {
    ResolvedServiceConfig {
        feishu: None,
        auth,
        mobile_http: None,
        local_workbench: None,
        web_retrieval: None,
        subagents: Default::default(),
        bind_address: "127.0.0.1:50051".parse().expect("valid loopback addr"),
        database_url: config::default_database_url(),
        profile_dir: config::default_profile_dir(),
        workspace_root: std::env::temp_dir(),
        sandbox: None,
        approval: None,
        scheduler: config::default_scheduler_config(),
        background_scheduler_enabled: config::default_background_scheduler_enabled(),
        background_scheduler_tick_interval_ms:
            config::default_background_scheduler_tick_interval_ms(),
        channel_delivery_ticker_enabled: config::default_channel_delivery_ticker_enabled(),
        channel_delivery_tick_interval_ms: config::default_channel_delivery_tick_interval_ms(),
        channel_delivery_tick_batch_limit: config::default_channel_delivery_tick_batch_limit(),
        channel_delivery_ticker_adapter_ids: config::default_channel_delivery_ticker_adapter_ids(),
        channel_delivery_worker_lease_enabled:
            config::default_channel_delivery_worker_lease_enabled(),
        channel_delivery_worker_lease_ttl_ms: config::default_channel_delivery_worker_lease_ttl_ms(
        ),
        channel_delivery_worker_holder_id: config::default_channel_delivery_worker_holder_id(),
        channel_streaming: config::ResolvedChannelStreamingConfig {
            enabled: config::default_channel_streaming_enabled(),
            stream_update_interval_ms: config::default_channel_stream_update_interval_ms(),
            stream_min_chars_delta: config::default_channel_stream_min_chars_delta(),
            edit_failure_threshold: config::default_channel_stream_edit_failure_threshold(),
        },
        memory_deposition_policy: Default::default(),
        semantic_memory: Default::default(),
        history_evidence: Default::default(),
        knowledge_feedback: Default::default(),
        max_model_tool_turns: config::default_max_model_tool_turns(),
        session_tool_budget: None,
        plan_mode_default: false,
        skill_discovery_tools_enabled: true,
        skill_daily_use_ui_enabled: true,
        skill_proposal_creation_enabled: true,
        session_skill_prompt_inheritance_enabled: true,
        session_skill_cleanup_enabled: true,
        session_skill_cleanup_interval_secs: 60,
        session_skill_proposal_retention_secs: 604_800,
        session_skill_cleanup_batch_limit: 100,
        llm_compaction_policy: Default::default(),
        llm_compaction_breaker_policy: Default::default(),
        calibration_rollout_policy: None,
        semantic_fold_runtime_config: Default::default(),
        chat_model: ResolvedChatModelConfig::stub_default(),
    }
}

#[test]
fn team_serve_guard_accepts_team_enforced_and_rejects_local_or_missing_auth() {
    let team_auth = AuthProfileConfig {
        mode: AuthMode::TeamEnforced,
        channel_bridge_secret_ref: String::new(),
        listen_address: "127.0.0.1:8089".to_owned(),
        public_origin: Some("https://zen.example.com".to_owned()),
    };
    assert!(zen_team::validate_team_serve_config(&base_service_config(Some(team_auth))).is_ok());

    let local_err = zen_team::validate_team_serve_config(&base_service_config(Some(
        AuthProfileConfig::local_dev(),
    )))
    .expect_err("zen-team must reject local_dev_single_user");
    assert!(
        local_err.to_string().contains("team_enforced"),
        "unexpected error: {local_err}"
    );
    assert!(
        local_err.to_string().contains("zen-personal"),
        "error should direct users to zen-personal: {local_err}"
    );

    assert!(
        zen_team::validate_team_serve_config(&base_service_config(None)).is_err(),
        "zen-team must fail closed when auth config is absent"
    );
}

#[test]
fn team_cli_exposes_only_team_commands_and_rejects_personal_commands() {
    let bin = env!("CARGO_BIN_EXE_zen-team");
    let help = Command::new(bin)
        .arg("--help")
        .output()
        .expect("run --help");
    assert!(help.status.success());
    let stdout = String::from_utf8_lossy(&help.stdout);
    for expected in [
        "serve",
        "team-admin",
        "check-team-deployment",
        "check-team-open-gate",
        "repository-credential",
        "healthcheck",
    ] {
        assert!(
            stdout.contains(expected),
            "zen-team --help missing `{expected}`:\n{stdout}"
        );
    }

    for forbidden in [
        "init-profile",
        "approve-readonly-http-mcp",
        "confirm-remote-stop",
    ] {
        let output = Command::new(bin)
            .arg(forbidden)
            .output()
            .expect("invoke forbidden subcommand");
        assert!(
            !output.status.success(),
            "zen-team must not expose personal subcommand `{forbidden}`"
        );
    }
}

#[test]
fn team_serve_binary_fails_closed_on_local_dev_profile() {
    let temp = tempfile::tempdir().expect("tempdir");
    let profile_dir = temp.path().join(".zen-agent");
    fs::create_dir_all(&profile_dir).expect("create profile_dir");
    fs::write(
        profile_dir.join("service.json"),
        r#"{
  "bind_address": "127.0.0.1:50051",
  "auth": {
    "mode": "local_dev_single_user"
  },
  "chat_model": {
    "provider": "stub"
  }
}"#,
    )
    .expect("write service.json");

    let output = Command::new(env!("CARGO_BIN_EXE_zen-team"))
        .args(["serve", "--profile-dir"])
        .arg(&profile_dir)
        .output()
        .expect("run zen-team serve");
    assert!(
        !output.status.success(),
        "zen-team serve must exit non-zero for local_dev_single_user profile"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("team_enforced") && stderr.contains("zen-personal"),
        "expected fail-closed edition error on stderr, got:\n{stderr}"
    );
}

#[test]
fn team_serve_never_falls_back_to_cwd_dot_zen_agent() {
    if std::path::Path::new("/etc/zen-agent/service.json").exists() {
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let cwd_profile = temp.path().join(".zen-agent");
    fs::create_dir_all(&cwd_profile).expect("create .zen-agent");
    // Even if a team_enforced profile sits in CWD/.zen-agent, zen-team without
    // --profile-dir must look at /etc/zen-agent and never fall back to .zen-agent.
    fs::write(
        cwd_profile.join("service.json"),
        r#"{
  "bind_address": "127.0.0.1:0",
  "auth": {
    "mode": "team_enforced",
    "public_origin": "https://cwd-sentinel.example.com"
  },
  "chat_model": {
    "provider": "stub"
  }
}"#,
    )
    .expect("write cwd service.json");

    let output = Command::new(env!("CARGO_BIN_EXE_zen-team"))
        .args(["serve"])
        .current_dir(temp.path())
        .env_remove("ZEN_AGENT_PROFILE_DIR")
        .output()
        .expect("run zen-team serve without --profile-dir");
    assert!(
        !output.status.success(),
        "zen-team serve must fail closed instead of falling back to ./.zen-agent"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("/etc/zen-agent") && stderr.contains("missing team service.json"),
        "expected FHS fail-closed error on stderr, got:\n{stderr}"
    );
}
