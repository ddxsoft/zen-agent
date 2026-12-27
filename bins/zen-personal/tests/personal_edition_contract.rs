use std::fs;
use std::process::Command;
use zen_agent_core::{AuthMode, AuthProfileConfig, FeishuProfileConfig};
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
fn personal_serve_guard_accepts_local_dev_and_rejects_team_or_missing_auth() {
    assert!(
        zen_personal::validate_personal_serve_config(&base_service_config(Some(
            AuthProfileConfig::local_dev()
        )))
        .is_ok()
    );

    let team_auth = AuthProfileConfig {
        mode: AuthMode::TeamEnforced,
        channel_bridge_secret_ref: String::new(),
        listen_address: "127.0.0.1:8089".to_owned(),
        public_origin: Some("https://zen.example.com".to_owned()),
    };
    let team_err =
        zen_personal::validate_personal_serve_config(&base_service_config(Some(team_auth)))
            .expect_err("zen-personal must reject team_enforced");
    assert!(
        team_err.to_string().contains("local_dev_single_user"),
        "unexpected error: {team_err}"
    );
    assert!(
        team_err.to_string().contains("zen-team"),
        "error should direct users to zen-team: {team_err}"
    );

    assert!(
        zen_personal::validate_personal_serve_config(&base_service_config(None)).is_err(),
        "zen-personal must fail closed when auth config is absent"
    );
}

#[test]
fn personal_cli_exposes_only_personal_commands_and_rejects_team_commands() {
    let bin = env!("CARGO_BIN_EXE_zen-personal");
    let help = Command::new(bin)
        .arg("--help")
        .output()
        .expect("run --help");
    assert!(help.status.success());
    let stdout = String::from_utf8_lossy(&help.stdout);
    for expected in [
        "serve",
        "init-profile",
        "approve-readonly-http-mcp",
        "confirm-remote-stop",
        "healthcheck",
    ] {
        assert!(
            stdout.contains(expected),
            "zen-personal --help missing `{expected}`:\n{stdout}"
        );
    }

    for forbidden in [
        "team-admin",
        "check-team-deployment",
        "check-team-open-gate",
        "repository-credential",
    ] {
        let output = Command::new(bin)
            .arg(forbidden)
            .output()
            .expect("invoke forbidden subcommand");
        assert!(
            !output.status.success(),
            "zen-personal must not expose team subcommand `{forbidden}`"
        );
    }
}

#[test]
fn personal_init_profile_creates_workspace_profile_and_serve_rejects_team_profile() {
    let bin = env!("CARGO_BIN_EXE_zen-personal");
    let temp = tempfile::tempdir().expect("tempdir");

    let init_out = Command::new(bin)
        .args(["init-profile", "--root-dir"])
        .arg(temp.path())
        .output()
        .expect("run zen-personal init-profile");
    assert!(
        init_out.status.success(),
        "init-profile failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&init_out.stdout),
        String::from_utf8_lossy(&init_out.stderr)
    );
    let profile_dir = temp.path().join(".zen-agent");
    assert!(profile_dir.join("service.json").is_file());
    assert!(profile_dir.join("client.json").is_file());
    let loaded =
        zen_agent_core::personal_profile::load_personal_service_profile_config(&profile_dir)
            .expect("load personal service.json")
            .expect("service.json present");
    assert_eq!(
        loaded.auth.as_ref().map(|a| a.mode),
        Some(AuthMode::LocalDevSingleUser)
    );
    let sandbox = loaded
        .sandbox
        .as_ref()
        .expect("zen-personal init-profile must configure native local sandbox");
    assert!(
        sandbox.enabled,
        "zen-personal init-profile must enable sandbox"
    );
    assert_eq!(
        sandbox.routing.local_interactive,
        zen_agent_core::SandboxRouteProfile::NativePreferred,
        "zen-personal init-profile must route local_interactive to NativePreferred"
    );
    assert!(
        loaded.approval.is_some(),
        "zen-personal init-profile must preconfigure supervised approval policy"
    );

    let team_profile_dir = temp.path().join("team-profile");
    fs::create_dir_all(&team_profile_dir).expect("create team profile dir");
    fs::write(
        team_profile_dir.join("service.json"),
        r#"{
  "bind_address": "127.0.0.1:50051",
  "auth": {
    "mode": "team_enforced",
    "public_origin": "https://zen.example.com"
  },
  "chat_model": {
    "provider": "stub"
  }
}"#,
    )
    .expect("write team service.json");

    let serve_out = Command::new(bin)
        .args(["serve", "--profile-dir"])
        .arg(&team_profile_dir)
        .output()
        .expect("run zen-personal serve");
    assert!(
        !serve_out.status.success(),
        "zen-personal serve must exit non-zero for team_enforced profile"
    );
    let stderr = String::from_utf8_lossy(&serve_out.stderr);
    assert!(
        stderr.contains("local_dev_single_user") && stderr.contains("zen-team"),
        "expected fail-closed edition error on stderr, got:\n{stderr}"
    );
}

#[test]
fn personal_serve_guard_rejects_feishu_and_points_to_zen_team() {
    let mut config = base_service_config(Some(AuthProfileConfig::local_dev()));
    config.feishu = Some(FeishuProfileConfig {
        app_id: "cli_test_app".to_owned(),
        tenant_key: "test_tenant".to_owned(),
        app_secret_ref: "env:ZEN_TEST_FEISHU_APP_SECRET".to_owned(),
        verification_token_ref: "env:ZEN_TEST_FEISHU_VERIFICATION_TOKEN".to_owned(),
        encrypt_key_ref: None,
        callback_public_url: "https://zen.example.com/feishu/callback".to_owned(),
        webhook_listen_addr: "127.0.0.1:8091".to_owned(),
        login: None,
    });

    let feishu_err = zen_personal::validate_personal_serve_config(&config)
        .expect_err("zen-personal must reject Feishu team channel configuration");
    let msg = feishu_err.to_string();
    assert!(
        msg.contains("zen-team"),
        "error should direct personal users to zen-team, got: {msg}"
    );
    assert!(
        msg.to_lowercase().contains("feishu"),
        "error should name the Feishu configuration, got: {msg}"
    );
}

#[test]
fn personal_serve_binary_fails_closed_on_feishu_profile() {
    let temp = tempfile::tempdir().expect("tempdir");
    let profile_dir = temp.path().join("feishu-profile");
    fs::create_dir_all(&profile_dir).expect("create feishu profile dir");
    fs::write(
        profile_dir.join("service.json"),
        r#"{
  "bind_address": "127.0.0.1:50051",
  "auth": {
    "mode": "local_dev_single_user",
    "channel_bridge_secret_ref": "env:ZEN_TEST_BRIDGE_SECRET"
  },
  "feishu": {
    "app_id": "cli_test_app",
    "tenant_key": "test_tenant",
    "app_secret_ref": "env:ZEN_TEST_FEISHU_APP_SECRET",
    "verification_token_ref": "env:ZEN_TEST_FEISHU_VERIFICATION_TOKEN",
    "callback_public_url": "https://zen.example.com/feishu/callback"
  },
  "chat_model": {
    "provider": "stub"
  }
}"#,
    )
    .expect("write feishu service.json");

    let output = Command::new(env!("CARGO_BIN_EXE_zen-personal"))
        .args(["serve", "--profile-dir"])
        .arg(&profile_dir)
        .env("ZEN_TEST_BRIDGE_SECRET", "0123456789abcdef0123456789abcdef")
        .env("ZEN_TEST_FEISHU_APP_SECRET", "test-app-secret")
        .env(
            "ZEN_TEST_FEISHU_VERIFICATION_TOKEN",
            "test-verification-token",
        )
        .output()
        .expect("run zen-personal serve");
    assert!(
        !output.status.success(),
        "zen-personal serve must exit non-zero for a Feishu profile"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("zen-team") && stderr.to_lowercase().contains("feishu"),
        "expected fail-closed Feishu edition error directing to zen-team, got:\n{stderr}"
    );
}
