use std::fs;
use std::path::PathBuf;

fn format_gate_source() -> String {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(workspace.join("scripts/check-workspace-format.ps1"))
        .expect("the Windows-safe workspace format gate must exist")
}

#[test]
fn format_gate_checks_every_workspace_package_serially() {
    let source = format_gate_source();

    for required in [
        "cargo metadata --no-deps --format-version 1",
        "workspace_members",
        "cargo fmt --package",
        "--check",
    ] {
        assert!(
            source.contains(required),
            "missing format-gate contract: {required}"
        );
    }

    for forbidden in ["cargo fmt --all", "Start-Job", "ForEach-Object -Parallel"] {
        assert!(
            !source
                .to_ascii_lowercase()
                .contains(&forbidden.to_ascii_lowercase()),
            "long-command-line or parallel format invocation found: {forbidden}"
        );
    }
}
