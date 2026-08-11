use std::fs;
use std::path::PathBuf;

fn validator_source() -> String {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(workspace.join("scripts/validate-v0.18.3-m4-core-gates.ps1"))
        .expect("M4 core-gate validator must exist")
}

#[test]
fn validator_preserves_the_required_serial_gate_contract() {
    let source = validator_source();
    let commands = [
        "cargo test -p zen-agent-cli --test cli_chat_ask_mode_matrix -- --list",
        "cargo test -p zen-agent-cli --test cli_launch_resolver_smoke",
        "cargo test -p zen-agent-cli --test cli_ask_pipe_smoke",
        "cargo test -p zen-agent-cli --test cli_ask_each_line_smoke",
        "cargo test -p zen-agent-cli --test cli_empty_turn_request_smoke",
        "cargo test -p zen-agent-cli --test cli_presentation_parity_smoke",
        "cargo test -p zen-agent-tui --test tui_presentation_parity_smoke",
        "cargo test -p zen-agent-tui-app --test operator_views_snapshot",
        "cargo test -p zen-agent-tui-app --test event_loop_fairness_smoke submit_dispatch_is_non_blocking_and_resize_still_draws -- --exact",
        "cargo test -p zen-agent-tui-app --test m6_security_closure",
        "cargo test -p zen-agent-tui-app --test diagnostics_provider_error_safety",
        "cargo test -p zen-agent-cli --test cli_output_redaction_property",
        "cargo test -p zen-agent-cli --test cli_launch_pty_smoke zen_explicit_legacy_launches_quits_and_restores -- --exact",
        "cargo test -p zen-agent-service --test v0_18_3_m4_artifact_identity_smoke",
    ];

    let mut previous = 0;
    for command in commands {
        let position = source
            .find(command)
            .unwrap_or_else(|| panic!("missing required gate command: {command}"));
        assert!(
            position >= previous,
            "gate commands must remain in serial order"
        );
        previous = position;
    }

    for required in [
        "$env:CARGO_BUILD_JOBS = '1'",
        "Assert-NonZeroDiscovery",
        "dependency_scans",
        "restore_failure",
        "checks.Count -ne 7",
    ] {
        assert!(
            source.contains(required),
            "missing validator contract: {required}"
        );
    }
    for forbidden in ["Start-Job", "ForEach-Object -Parallel", "v0.18.4", "linux"] {
        assert!(
            !source
                .to_ascii_lowercase()
                .contains(&forbidden.to_ascii_lowercase()),
            "out-of-scope or parallel command found: {forbidden}"
        );
    }
}
