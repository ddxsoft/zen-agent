use zen_agent_cli::doctor::{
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