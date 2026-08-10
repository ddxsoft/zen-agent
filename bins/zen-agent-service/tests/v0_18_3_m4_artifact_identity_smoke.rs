use std::path::PathBuf;
use std::process::Command;

#[test]
fn release_packages_share_v0_18_3_workspace_identity() {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|path| path.parent())
        .expect("workspace root")
        .to_owned();
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(&workspace)
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid cargo metadata JSON");
    let packages = metadata["packages"].as_array().expect("metadata packages");
    for name in [
        "zen-agent-service",
        "zen-agent-cli",
        "zen-agent-tui",
        "zen-agent-acp",
    ] {
        let package = packages
            .iter()
            .find(|package| package["name"] == name)
            .unwrap_or_else(|| panic!("missing release package {name}"));
        assert_eq!(package["version"], "0.18.3", "version drift for {name}");
    }
    assert_eq!(env!("CARGO_PKG_VERSION"), "0.18.3");
}
