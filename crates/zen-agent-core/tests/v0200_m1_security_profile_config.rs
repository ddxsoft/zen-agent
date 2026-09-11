use serde_json::{json, Value};
use zen_agent_core::{ResolvedApprovalEnablement, ResolvedSandboxEnablement, ServiceProfileConfig};

fn valid_value() -> Value {
    serde_json::from_str(r#"{
      "bind_address":"127.0.0.1:50051",
      "chat_model":{"provider":"stub"},
      "sandbox":{
        "enabled":true,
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
    .unwrap()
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
fn every_new_nested_security_block_denies_unknown_fields() {
    let paths = [
        vec!["sandbox"],
        vec!["sandbox", "routing"],
        vec!["sandbox", "docker"],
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
fn profile_loader_runs_security_validation_before_returning_config() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("service.json");
    let mut invalid = valid_value();
    invalid["sandbox"]["docker"]["run_as_non_root"] = json!(false);
    std::fs::write(&path, serde_json::to_vec(&invalid)?)?;
    assert!(zen_agent_core::load_service_profile_config(&path).is_err());
    Ok(())
}
