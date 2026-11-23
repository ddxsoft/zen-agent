use serde_json::Value;
use std::{path::Path, process::Command};

fn preflight(profile: &Path) -> (std::process::Output, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_zen-agent-service"))
        .args(["check-team-deployment", "--profile-dir"])
        .arg(profile)
        .env_remove("ZEN_AGENT_MODEL_PROVIDER")
        .env_remove("ZEN_AGENT_WORKSPACE_ROOT")
        .output()
        .expect("execute deployment preflight");
    let report = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "preflight must emit JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output, report)
}

#[test]
fn invalid_profile_reports_failure_without_exposing_config_or_creating_state() {
    let profile = tempfile::tempdir().unwrap();
    let secret = "private-profile-fixture-token";
    std::fs::write(profile.path().join("service.json"), secret).unwrap();

    let (output, report) = preflight(profile.path());
    assert!(!output.status.success());
    assert_eq!(report["ready"], false);
    assert_eq!(report["checks"][0]["name"], "profile");
    assert_eq!(report["checks"][0]["code"], "profile_invalid");
    assert!(!String::from_utf8_lossy(&output.stdout).contains(secret));
    assert!(!String::from_utf8_lossy(&output.stderr).contains(secret));
    assert_eq!(std::fs::read_dir(profile.path()).unwrap().count(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn team_profile_reports_workspace_and_socket_failures_independently() {
    let profile = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let mut config: Value = serde_json::from_str(include_str!(
        "../../../packaging/team/service.team.example.json"
    ))
    .unwrap();
    config.as_object_mut().unwrap().remove("feishu");
    config["chat_model"] = serde_json::json!({"provider": "stub"});
    config["workspace_root"] = serde_json::json!(workspace.path().join("missing"));
    config["sandbox"]["docker"]["control"]["endpoint"] =
        serde_json::json!(format!("unix://{}/missing.sock", profile.path().display()));
    std::fs::write(
        profile.path().join("service.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();

    let (output, report) = preflight(profile.path());
    assert!(!output.status.success());
    assert_eq!(report["ready"], false);
    let checks = report["checks"].as_array().unwrap();
    let check = |name| checks.iter().find(|entry| entry["name"] == name).unwrap();
    assert_eq!(check("profile")["status"], "passed");
    assert_eq!(check("workspace")["code"], "workspace_unwritable");
    assert_eq!(check("docker_socket")["code"], "docker_socket_invalid");
    assert_eq!(check("docker_image")["status"], "skipped");
    assert_eq!(std::fs::read_dir(workspace.path()).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(profile.path()).unwrap().count(), 1);

    config["workspace_root"] = serde_json::json!(workspace.path());
    std::fs::write(
        profile.path().join("service.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    let (output, report) = preflight(profile.path());
    let checks = report["checks"].as_array().unwrap();
    let check = |name| checks.iter().find(|entry| entry["name"] == name).unwrap();
    assert!(!output.status.success());
    assert_eq!(check("workspace")["status"], "passed");
    assert!(matches!(
        check("workspace_gid")["status"].as_str(),
        Some("passed" | "failed")
    ));
    assert_eq!(std::fs::read_dir(workspace.path()).unwrap().count(), 0);
}
