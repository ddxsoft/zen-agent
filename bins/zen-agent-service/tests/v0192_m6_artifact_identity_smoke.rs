use std::process::Command;

const RELEASE_VERSION: &str = "0.19.2";

fn workspace_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|path| path.parent())
        .expect("workspace root")
        .to_owned()
}

#[test]
fn current_workspace_artifacts_resolve_to_v0192_and_lockfile_agrees() {
    let workspace = workspace_root();
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(&workspace)
        .output()
        .expect("cargo metadata");
    assert!(output.status.success(), "cargo metadata must succeed");

    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("metadata JSON");
    let packages = metadata["packages"].as_array().expect("workspace packages");
    assert_eq!(packages.len(), 16, "workspace package cardinality");

    let lockfile = std::fs::read_to_string(workspace.join("Cargo.lock")).expect("Cargo.lock");
    for package in packages {
        let name = package["name"].as_str().expect("package name");
        assert_eq!(
            package["version"].as_str(),
            Some(RELEASE_VERSION),
            "metadata identity drift for {name}"
        );
        let lock_entry = format!("name = \"{name}\"\nversion = \"{RELEASE_VERSION}\"");
        assert!(
            lockfile.contains(&lock_entry),
            "Cargo.lock identity drift for {name}"
        );
    }

    assert_eq!(env!("CARGO_PKG_VERSION"), RELEASE_VERSION);
}

#[test]
fn historical_release_identifiers_remain_explicitly_historical() {
    let workspace = workspace_root();
    for path in [
        "docs/architecture/v0.19/v0.19.0/2026-08-25-zen-agent-v0.19.0-development-closure.md",
        "docs/operations/2026-08-25-zen-agent-v0.19.0-context-planning-operator-guide.md",
    ] {
        assert!(
            workspace.join(path).is_file(),
            "historical release record must remain available: {path}"
        );
    }
}
