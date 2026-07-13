use std::fs;
use zen_agent_core::LocalProfileLayout;
use zen_agent_cli::doctor::{
    inspect_local_checks_for_test,
    render_doctor_human, render_doctor_json, DoctorCheckResult, DoctorCheckStatus, DoctorReport,
};

fn sample_report() -> DoctorReport {
    DoctorReport::from_checks(
        vec![
            DoctorCheckResult::pass("service_probe", "service reachable"),
            DoctorCheckResult::warn(
                "mcp_aggregate",
                "1 of 2 enabled MCP servers failed",
                "Inspect the failed server with `zen mcp inspect <server-id>`.",
            ),
        ],
        false,
    )
}

#[test]
fn doctor_human_output_uses_stable_status_and_remediation() {
    let rendered = render_doctor_human(&sample_report());
    assert!(rendered.contains("[PASS] service_probe: service reachable"));
    assert!(rendered.contains("[WARN] mcp_aggregate:"));
    assert!(rendered.contains("remediation:"));
}

#[test]
fn doctor_json_output_is_valid() -> anyhow::Result<()> {
    let value: serde_json::Value = serde_json::from_str(&render_doctor_json(&sample_report())?)?;
    assert_eq!(value["ok"], true);
    assert_eq!(value["exit_code"], 0);
    assert_eq!(value["checks"][0]["name"], "service_probe");
    assert_eq!(value["checks"][1]["status"], "warn");
    Ok(())
}

#[test]
fn doctor_report_exit_codes_are_stable() {
    let ordinary = DoctorReport::from_checks(
        vec![DoctorCheckResult::fail(
            "profile_dir",
            "missing",
            "Create the directory.",
        )],
        false,
    );
    let unreachable = DoctorReport::from_checks(
        vec![DoctorCheckResult::fail(
            "service_probe",
            "unreachable",
            "Start the service.",
        )],
        true,
    );
    assert_eq!(ordinary.exit_code, 1);
    assert_eq!(unreachable.exit_code, 2);
}
#[test]
fn doctor_local_checks_accept_readable_profile_and_absent_config() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    fs::create_dir_all(&profile)?;
    let checks = inspect_local_checks_for_test(profile, None);
    assert_eq!(checks[0].name, "profile_dir");
    assert_eq!(checks[0].status, DoctorCheckStatus::Pass);
    assert_eq!(checks[1].name, "client_config");
    assert_eq!(checks[1].status, DoctorCheckStatus::Pass);
    Ok(())
}

#[test]
fn doctor_local_checks_reject_missing_profile_and_invalid_config() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    fs::create_dir_all(&profile)?;
    let layout = LocalProfileLayout::from_profile_dir(&profile);
    fs::write(&layout.client_config_path, "{not json")?;
    let checks = inspect_local_checks_for_test(profile.clone(), None);
    assert_eq!(checks[1].status, DoctorCheckStatus::Fail);
    fs::remove_dir_all(&profile)?;
    let missing = inspect_local_checks_for_test(profile, None);
    assert_eq!(missing[0].status, DoctorCheckStatus::Fail);
    Ok(())
}

#[test]
fn explicit_endpoint_remains_usable_when_client_config_is_invalid() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = LocalProfileLayout::from_profile_dir(temp.path().join("profile"));
    fs::create_dir_all(&layout.profile_dir)?;
    fs::write(&layout.client_config_path, "{not json")?;
    let endpoint = zen_agent_cli::doctor::resolve_doctor_endpoint_for_test(
        Some("http://127.0.0.1:61234".to_owned()),
        layout.profile_dir,
    );
    assert_eq!(endpoint.as_deref(), Some("http://127.0.0.1:61234"));
    Ok(())
}