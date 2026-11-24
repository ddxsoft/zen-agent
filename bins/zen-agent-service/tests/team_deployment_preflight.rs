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
    assert_eq!(check("secret_backend")["status"], "failed");
    assert_eq!(check("secret_backend")["code"], "secret_kek_unavailable");
    assert_eq!(std::fs::read_dir(workspace.path()).unwrap().count(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn secret_backend_preflight_validates_kek_permissions_and_passes_with_0600_kek() {
    use std::os::unix::fs::PermissionsExt;

    let profile = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let mut config: Value = serde_json::from_str(include_str!(
        "../../../packaging/team/service.team.example.json"
    ))
    .unwrap();
    config.as_object_mut().unwrap().remove("feishu");
    config["chat_model"] = serde_json::json!({"provider": "stub"});
    config["workspace_root"] = serde_json::json!(workspace.path());
    config["sandbox"]["docker"]["control"]["endpoint"] =
        serde_json::json!(format!("unix://{}/missing.sock", profile.path().display()));
    std::fs::write(
        profile.path().join("service.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();

    let kek_path = profile.path().join("secret.kek");
    std::fs::write(&kek_path, [0x5au8; 32]).unwrap();
    std::fs::set_permissions(&kek_path, std::fs::Permissions::from_mode(0o644)).unwrap();

    let (_, report_bad) = preflight(profile.path());
    let checks_bad = report_bad["checks"].as_array().unwrap();
    let secret_bad = checks_bad
        .iter()
        .find(|entry| entry["name"] == "secret_backend")
        .unwrap();
    assert_eq!(secret_bad["status"], "failed");
    assert_eq!(secret_bad["code"], "secret_kek_insecure_permissions");

    std::fs::set_permissions(&kek_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (_, report_ok) = preflight(profile.path());
    let checks_ok = report_ok["checks"].as_array().unwrap();
    let secret_ok = checks_ok
        .iter()
        .find(|entry| entry["name"] == "secret_backend")
        .unwrap();
    assert_eq!(secret_ok["status"], "passed");
}
