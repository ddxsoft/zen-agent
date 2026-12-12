use serde_json::{json, Value};
use zen_agent_core::{ResolvedApprovalEnablement, ResolvedSandboxEnablement, ServiceProfileConfig};

fn valid_value() -> Value {
    let mut value: Value = serde_json::from_str(r#"{
      "bind_address":"127.0.0.1:50051",
      "chat_model":{"provider":"stub"},
      "sandbox":{
        "enabled":true,
        "security_schema_revision":"v0.20.0-m2",
        "fallback":"deny",
        "routing":{
          "local_interactive":"native_preferred",
          "acp":"native_preferred",
          "channel":"docker_required",
          "scheduler":"docker_required",
          "untrusted_extension":"docker_required",
          "local_executable":"docker_required",
          "mcp_stdio":"docker_required"
        },
        "docker":{
          "enabled":true,
          "image":"agentos/local-test-runner@sha256:a06abdc95f32e60f55605272746d2140a8fb8bc9cfa09d41bf31b5c7ed89c3eb",
          "pull_policy":"never",
          "daemon":"local_only",
          "workspace_mount":"policy",
          "read_only_rootfs":true,
          "network":"none",
          "memory_mb":2048,
          "cpu_millis":2000,
          "pids_limit":128,
          "tmpfs_mb":512,
          "writable_layer_mb":64,
          "scratch_mb":512,
          "output_mb":64,
          "timeout_seconds":120,
          "max_input_bytes":1048576,
          "max_output_bytes":65536,
          "cap_drop_all":true,
          "no_new_privileges":true,
          "run_as_non_root":true
          ,"control":{
            "cli_path":"ABSOLUTE_DOCKER_PATH",
            "cli_trust_root":"ABSOLUTE_CLI_TRUST_ROOT",
            "allowed_cli_owners":["operator-owner"],
            "allowed_cli_write_principals":["operator-owner"],
            "allowed_cli_versions":["27.3.1"],
            "cli_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "endpoint":"unix:///var/run/docker.sock",
            "allowed_endpoint_owners":["service-owner"],
            "windows_pipe_servers":[],
            "control_timeout_seconds":15
          },
          "image_identity":{
            "platform":"linux/amd64",
            "index_digest":null,
            "manifest_digest":"sha256:a06abdc95f32e60f55605272746d2140a8fb8bc9cfa09d41bf31b5c7ed89c3eb",
            "config_digest":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "metadata_path":"ABSOLUTE_IDENTITY_PATH",
            "metadata_sha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
          },
          "container_identity":{"uid":65532,"gid":65532},
          "inode_limits":{"tmpfs":4096,"scratch":4096,"output":1024},
          "snapshot_max_entries":10000
        }
      },
      "approval":{
        "enabled":true,
        "preset":"supervised",
        "request_ttl_seconds":600,
        "default_decision_on_timeout":"deny",
        "allowed_scopes":["once","session","exact_rule"],
        "session_grant_ttl_seconds":28800,
        "exact_rule_grant_ttl_seconds":86400,
        "require_execution_audit":true,
        "background_without_operator":"deny",
        "risk_rules":{
          "read":"allow",
          "workspace_write":"approve",
          "process_execute":"approve",
          "network":"approve_once",
          "install":"approve_once",
          "destructive":"approve_once",
          "credential_access":"deny",
          "host_elevation":"approve_once"
        }
      }
    }"#)
    .unwrap();
    let absolute = std::env::current_exe().unwrap();
    value["sandbox"]["docker"]["control"]["cli_path"] = json!(absolute.to_string_lossy());
    value["sandbox"]["docker"]["control"]["cli_trust_root"] =
        json!(absolute.parent().unwrap().to_string_lossy());
    value["sandbox"]["docker"]["image_identity"]["metadata_path"] =
        json!(absolute.to_string_lossy());
    value
}

fn parse(value: Value) -> anyhow::Result<ServiceProfileConfig> {
    let config: ServiceProfileConfig = serde_json::from_value(value)?;
    config.validate_security()?;
    Ok(config)
}

#[test]
fn recommended_security_profile_parses_and_validates() -> anyhow::Result<()> {
    let config = parse(valid_value())?;
    assert_eq!(
        config.resolved_sandbox_enablement(),
        ResolvedSandboxEnablement::Enabled
    );
    assert_eq!(
        config.resolved_approval_enablement(),
        ResolvedApprovalEnablement::Enabled
    );
    Ok(())
}

#[test]
fn m6_upgrade_profile_selects_fenced_store_without_enabling_execution() -> anyhow::Result<()> {
    let security: Value = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0200-m6-upgrade-security.json"
    ))?;
    let mut profile = serde_json::json!({
        "bind_address": "127.0.0.1:50051",
        "chat_model": { "provider": "stub" }
    });
    profile["sandbox"] = security["sandbox"].clone();
    profile["approval"] = security["approval"].clone();
    let parsed = parse(profile)?;
    assert!(parsed.sandbox.is_some() && parsed.approval.is_some());
    assert_eq!(
        parsed.resolved_sandbox_enablement(),
        ResolvedSandboxEnablement::DenyProcessExecution
    );
    assert_eq!(
        parsed.resolved_approval_enablement(),
        ResolvedApprovalEnablement::DenyEffectfulExecution
    );
    Ok(())
}

#[test]
fn docker_cli_authority_accepts_an_explicit_trust_anchor_and_closed_principal_sets() {
    let mut value = valid_value();
    let cli = std::env::current_exe().unwrap();
    value["sandbox"]["docker"]["control"]["cli_trust_root"] =
        json!(cli.parent().unwrap().to_string_lossy());
    value["sandbox"]["docker"]["control"]["allowed_cli_owners"] = json!(["operator-owner"]);
    value["sandbox"]["docker"]["control"]["allowed_cli_write_principals"] =
        json!(["operator-owner"]);

    parse(value).unwrap();
}

#[test]
fn docker_cli_authority_rejects_invalid_anchor_or_open_principal_sets() {
    for (field, replacement) in [
        ("cli_trust_root", json!("relative/path")),
        ("allowed_cli_owners", json!([])),
        ("allowed_cli_write_principals", json!([])),
        ("allowed_cli_owners", json!(["untrusted-owner"])),
    ] {
        let mut value = valid_value();
        value["sandbox"]["docker"]["control"][field] = replacement;
        assert!(parse(value).is_err(), "{field}");
    }
}

#[test]
fn every_new_nested_security_block_denies_unknown_fields() {
    let paths = [
        vec!["sandbox"],
        vec!["sandbox", "routing"],
        vec!["sandbox", "docker"],
        vec!["sandbox", "docker", "control"],
        vec!["sandbox", "docker", "image_identity"],
        vec!["sandbox", "docker", "container_identity"],
        vec!["sandbox", "docker", "inode_limits"],
        vec!["approval"],
        vec!["approval", "risk_rules"],
    ];
    for path in paths {
        let mut value = valid_value();
        let mut target = &mut value;
        for segment in path {
            target = &mut target[segment];
        }
        target["unexpected"] = json!(true);
        assert!(serde_json::from_value::<ServiceProfileConfig>(value).is_err());
    }

    for (name, block) in [
        (
            "windows_native",
            json!({
                "enabled":true,"restricted_token":true,"job_object":true,
                "kill_process_tree":true,"network":"deny","timeout_seconds":120,
                "max_input_bytes":1048576,"max_output_bytes":65536,"unexpected":true
            }),
        ),
        (
            "linux_native",
            json!({
                "enabled":true,"landlock_required":true,"network_namespace":true,
                "resource_limits":true,"timeout_seconds":120,
                "max_input_bytes":1048576,"max_output_bytes":65536,"unexpected":true
            }),
        ),
        (
            "host_elevation",
            json!({
                "enabled":true,"interactive_only":true,"approval_scope":"once",
                "allowed_operations":["prepull_sandbox_image"],"unexpected":true
            }),
        ),
    ] {
        let mut value = valid_value();
        value["sandbox"][name] = block;
        assert!(serde_json::from_value::<ServiceProfileConfig>(value).is_err());
    }
}

#[test]
fn docker_control_configuration_is_explicit_and_fail_closed() {
    parse(valid_value()).expect("the complete M2 Docker control profile must be accepted");
    for (path, replacement) in [
        ("cli_path", json!("docker")),
        ("allowed_cli_versions", json!([])),
        ("allowed_cli_versions", json!(["27.3.1", "27.3.1"])),
        ("cli_sha256", json!("ABCDEF")),
        ("endpoint", json!("tcp://127.0.0.1:2375")),
        ("endpoint", json!("unix://relative.sock")),
        ("allowed_endpoint_owners", json!([])),
        ("control_timeout_seconds", json!(0)),
        ("control_timeout_seconds", json!(61)),
    ] {
        let mut value = valid_value();
        value["sandbox"]["docker"]["control"][path] = replacement;
        assert!(parse(value).is_err(), "control field {path} was accepted");
    }

    let mut npipe_without_server = valid_value();
    npipe_without_server["sandbox"]["docker"]["control"]["endpoint"] =
        json!("npipe:////./pipe/docker_engine");
    assert!(parse(npipe_without_server).is_err());

    let mut unix_with_server = valid_value();
    unix_with_server["sandbox"]["docker"]["control"]["windows_pipe_servers"] = json!([{
        "executable_path": std::env::current_exe().unwrap().to_string_lossy(),
        "sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
    }]);
    assert!(parse(unix_with_server).is_err());
}

#[test]
fn docker_control_identity_and_entry_ceilings_are_mandatory() {
    parse(valid_value()).expect("the complete M2 Docker identity profile must be accepted");
    for (block, field, replacement) in [
        ("container_identity", "uid", json!(0)),
        ("container_identity", "gid", json!(0)),
        ("inode_limits", "tmpfs", json!(0)),
        ("inode_limits", "scratch", json!(0)),
        ("inode_limits", "output", json!(0)),
        ("inode_limits", "tmpfs", json!(10_000_001_u64)),
    ] {
        let mut value = valid_value();
        value["sandbox"]["docker"][block][field] = replacement;
        assert!(parse(value).is_err(), "{block}.{field} was accepted");
    }
    for entries in [0_u64, 100_001] {
        let mut value = valid_value();
        value["sandbox"]["docker"]["snapshot_max_entries"] = json!(entries);
        assert!(
            parse(value).is_err(),
            "snapshot ceiling {entries} was accepted"
        );
    }
}

#[test]
fn docker_image_identity_must_match_the_immutable_image() {
    parse(valid_value()).expect("the complete M2 image identity profile must be accepted");
    for (field, replacement) in [
        ("platform", json!("windows/amd64")),
        ("platform", json!("linux/")),
        (
            "manifest_digest",
            json!(format!("sha256:{}", "d".repeat(64))),
        ),
        ("manifest_digest", json!("sha256:ABCDEF")),
        ("config_digest", json!("sha256:short")),
        ("index_digest", json!("sha256:short")),
        ("metadata_path", json!("relative/identity.json")),
        ("metadata_sha256", json!("ABCDEF")),
    ] {
        let mut value = valid_value();
        value["sandbox"]["docker"]["image_identity"][field] = replacement;
        assert!(
            parse(value).is_err(),
            "image identity field {field} was accepted"
        );
    }
}

#[test]
fn enabled_m1_docker_blocks_require_the_m2_schema_and_fields() {
    let mut no_revision = valid_value();
    no_revision["sandbox"]
        .as_object_mut()
        .unwrap()
        .remove("security_schema_revision");
    let error = parse(no_revision).unwrap_err().to_string();
    assert!(error.contains("sandbox docker config requires v0.20.0-m2 fields"));

    for field in [
        "control",
        "image_identity",
        "container_identity",
        "inode_limits",
        "snapshot_max_entries",
    ] {
        let mut value = valid_value();
        value["sandbox"]["docker"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(serde_json::from_value::<ServiceProfileConfig>(value).is_err());
    }

    let omitted: ServiceProfileConfig = serde_json::from_value(json!({
        "bind_address":"127.0.0.1:50051",
        "chat_model":{"provider":"stub"},
        "sandbox":null
    }))
    .unwrap();
    assert_eq!(
        omitted.resolved_sandbox_enablement(),
        ResolvedSandboxEnablement::DenyProcessExecution
    );
}

#[test]
fn docker_configuration_rejects_mutable_images_weak_controls_and_unbounded_values() {
    let cases: Vec<(&str, Value)> = vec![
        ("image", json!("agentos/local-test-runner:latest")),
        (
            "image",
            json!("agentos/local-test-runner@sha256:<release-digest>"),
        ),
        (
            "image",
            json!(format!("not a valid image @sha256:{}", "a".repeat(64))),
        ),
        (
            "image",
            json!(format!("agentos//runner@sha256:{}", "a".repeat(64))),
        ),
        (
            "image",
            json!(format!("agentos/Runner@sha256:{}", "a".repeat(64))),
        ),
        (
            "image",
            json!(format!("agentos/runner:tag@sha256:{}", "a".repeat(64))),
        ),
        ("pull_policy", json!("always")),
        ("daemon", json!("remote")),
        ("network", json!("deny")),
        ("cpu_millis", json!(0)),
        ("cpu_millis", json!(2.5)),
        ("writable_layer_mb", json!(0)),
        ("scratch_mb", json!(0)),
        ("output_mb", json!(0)),
        ("read_only_rootfs", json!(false)),
        ("cap_drop_all", json!(false)),
        ("no_new_privileges", json!(false)),
        ("run_as_non_root", json!(false)),
    ];
    for (field, replacement) in cases {
        let mut value = valid_value();
        value["sandbox"]["docker"][field] = replacement;
        assert!(parse(value).is_err(), "field {field} was accepted");
    }
    let mut legacy_cpu = valid_value();
    legacy_cpu["sandbox"]["docker"]
        .as_object_mut()
        .unwrap()
        .remove("cpu_millis");
    legacy_cpu["sandbox"]["docker"]["cpu_cores"] = json!(2);
    assert!(serde_json::from_value::<ServiceProfileConfig>(legacy_cpu).is_err());
}

#[test]
fn omitted_or_disabled_security_never_means_host_allow_or_auto_approve() {
    let omitted: ServiceProfileConfig = serde_json::from_value(json!({
        "bind_address":"127.0.0.1:50051",
        "chat_model":{"provider":"stub"}
    }))
    .unwrap();
    assert_eq!(
        omitted.resolved_sandbox_enablement(),
        ResolvedSandboxEnablement::DenyProcessExecution
    );
    assert_eq!(
        omitted.resolved_approval_enablement(),
        ResolvedApprovalEnablement::DenyEffectfulExecution
    );

    let mut disabled = valid_value();
    disabled["sandbox"]["enabled"] = json!(false);
    disabled["approval"]["enabled"] = json!(false);
    let disabled = parse(disabled).unwrap();
    assert_eq!(
        disabled.resolved_sandbox_enablement(),
        ResolvedSandboxEnablement::DenyProcessExecution
    );
    assert_eq!(
        disabled.resolved_approval_enablement(),
        ResolvedApprovalEnablement::DenyEffectfulExecution
    );
}

#[test]
fn approval_policy_can_only_tighten_supervised_baseline_and_ttl_ceilings() {
    let cases = [
        ("request_ttl_seconds", json!(601)),
        ("request_ttl_seconds", json!(0)),
        ("session_grant_ttl_seconds", json!(28801)),
        ("exact_rule_grant_ttl_seconds", json!(86401)),
        ("require_execution_audit", json!(false)),
    ];
    for (field, replacement) in cases {
        let mut value = valid_value();
        value["approval"][field] = replacement;
        assert!(parse(value).is_err(), "field {field} was accepted");
    }

    for (risk, modes) in [
        ("workspace_write", ["allow", "allow"]),
        ("process_execute", ["allow", "allow"]),
        ("network", ["allow", "approve"]),
        ("install", ["allow", "approve"]),
        ("destructive", ["allow", "approve"]),
        ("host_elevation", ["allow", "approve"]),
        ("credential_access", ["allow", "approve"]),
    ] {
        for mode in modes {
            let mut value = valid_value();
            value["approval"]["risk_rules"][risk] = json!(mode);
            assert!(parse(value).is_err(), "{risk}={mode} was accepted");
        }
    }

    let mut unknown_scope = valid_value();
    unknown_scope["approval"]["allowed_scopes"] = json!(["permanent"]);
    assert!(serde_json::from_value::<ServiceProfileConfig>(unknown_scope).is_err());
}

#[test]
fn routing_native_controls_and_host_elevation_fail_closed() {
    for route in [
        "channel",
        "scheduler",
        "untrusted_extension",
        "local_executable",
        "mcp_stdio",
    ] {
        let mut value = valid_value();
        value["sandbox"]["routing"][route] = json!("native_preferred");
        assert!(parse(value).is_err(), "route {route} was broadened");
    }

    let mut value = valid_value();
    value["sandbox"]["windows_native"] = json!({
        "enabled":true,"restricted_token":false,"job_object":true,
        "kill_process_tree":true,"network":"deny","timeout_seconds":120,
        "max_input_bytes":1048576,"max_output_bytes":65536
    });
    assert!(parse(value).is_err());

    for invalid in [
        json!({"enabled":true,"interactive_only":false,"approval_scope":"once","allowed_operations":["prepull_sandbox_image"]}),
        json!({"enabled":true,"interactive_only":true,"approval_scope":"session","allowed_operations":["prepull_sandbox_image"]}),
        json!({"enabled":true,"interactive_only":true,"approval_scope":"once","allowed_operations":[]}),
    ] {
        let mut value = valid_value();
        value["sandbox"]["host_elevation"] = invalid;
        assert!(parse(value).is_err());
    }
}

#[test]
fn v0200_rejects_even_fully_allowlisted_host_elevation() {
    for sandbox_enabled in [true, false] {
        let mut value = valid_value();
        value["sandbox"]["enabled"] = json!(sandbox_enabled);
        value["sandbox"]["host_elevation"] = json!({
            "enabled":true,"interactive_only":true,"approval_scope":"once",
            "allowed_operations":["prepull_sandbox_image"]
        });
        let error = parse(value).expect_err("v0.20.0 must not enable host elevation");
        assert!(error
            .to_string()
            .contains("sandbox.host_elevation.unavailable_v0200"));
    }
}

#[test]
fn v0200_preserves_disabled_host_elevation_configuration() -> anyhow::Result<()> {
    let mut value = valid_value();
    value["sandbox"]["host_elevation"] = json!({
        "enabled":false,"interactive_only":true,"approval_scope":"once",
        "allowed_operations":["prepull_sandbox_image"]
    });
    let config = parse(value)?;
    assert!(!config.sandbox.unwrap().host_elevation.unwrap().enabled);
    Ok(())
}

#[test]
fn profile_loader_runs_security_validation_before_returning_config() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("service.json");
    let mut invalid = valid_value();
    invalid["sandbox"]["docker"]["run_as_non_root"] = json!(false);
    std::fs::write(&path, serde_json::to_vec(&invalid)?)?;
    assert!(zen_agent_core::load_service_profile_config(&path).is_err());
    Ok(())
}

#[test]
fn packaging_team_service_template_validates_against_schema() -> anyhow::Result<()> {
    let raw = include_str!("../../../packaging/team/service.team.example.json");
    let mut value: Value = serde_json::from_str(raw)?;
    let absolute = std::env::current_exe()?;
    // On Windows hosts, Linux template paths fail Path::is_absolute(); swap to a valid local path for schema check.
    value["sandbox"]["docker"]["control"]["cli_path"] = json!(absolute.to_string_lossy());
    value["sandbox"]["docker"]["control"]["cli_trust_root"] =
        json!(absolute.parent().unwrap().to_string_lossy());
    value["sandbox"]["docker"]["image_identity"]["metadata_path"] =
        json!(absolute.to_string_lossy());
    let config: ServiceProfileConfig = serde_json::from_value(value)?;
    config.validate_security()?;
    assert_eq!(
        config.auth.as_ref().map(|a| a.mode),
        Some(zen_agent_core::AuthMode::TeamEnforced)
    );
    assert!(config
        .feishu
        .as_ref()
        .and_then(|f| f.login.as_ref())
        .is_none());
    Ok(())
}
