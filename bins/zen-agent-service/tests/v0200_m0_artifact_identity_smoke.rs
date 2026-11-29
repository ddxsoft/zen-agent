use std::process::Command;

const RELEASE_VERSION: &str = "0.26.0-rc.1";
const WORKSPACE_PACKAGE_COUNT: usize = 25;

fn workspace_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|path| path.parent())
        .expect("workspace root")
        .to_owned()
}

#[test]
fn workspace_packages_and_lockfile_share_release_identity() {
    let workspace = workspace_root();
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--locked",
            "--offline",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .current_dir(&workspace)
        .output()
        .expect("cargo metadata");
    assert!(output.status.success(), "cargo metadata must succeed");

    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("metadata JSON");
    let packages = metadata["packages"].as_array().expect("workspace packages");
    assert_eq!(packages.len(), WORKSPACE_PACKAGE_COUNT);

    let lockfile = std::fs::read_to_string(workspace.join("Cargo.lock")).expect("Cargo.lock");
    for package in packages {
        let name = package["name"].as_str().expect("package name");
        assert_eq!(
            package["version"].as_str(),
            Some(RELEASE_VERSION),
            "metadata identity drift for {name}"
        );
        assert!(
            lockfile.contains(&format!(
                "name = \"{name}\"\nversion = \"{RELEASE_VERSION}\""
            )),
            "Cargo.lock identity drift for {name}"
        );
    }
    assert_eq!(env!("CARGO_PKG_VERSION"), RELEASE_VERSION);
}

#[test]
fn v0192_release_records_remain_historical_inputs_only() {
    let workspace = workspace_root();
    assert!(
        workspace
            .join("docs/architecture/v0.19/v0.19.2/2026-08-30-zen-agent-v0.19.2-development-milestones.md")
            .is_file()
    );
    assert!(
        workspace
            .join("docs/architecture/v0.19/v0.19.2/2026-08-30-zen-agent-v0.19.2-retrieval-calibration-formal-qualification-design.md")
            .is_file()
    );
    assert!(workspace
        .join("scripts/v0192-m6-qualification-common.ps1")
        .is_file());
}
