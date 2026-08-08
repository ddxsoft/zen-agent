use std::fs;
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root should resolve")
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path.as_ref())
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.as_ref().display()))
}

#[test]
fn workspace_contains_one_way_tui_app_crate_dependency() {
    let root = workspace_root();
    let crate_dir = root.join("crates/zen-agent-tui-app");
    assert!(crate_dir.is_dir(), "zen-agent-tui-app crate must exist");

    let workspace = read(root.join("Cargo.toml"));
    assert!(workspace.contains("\"crates/zen-agent-tui-app\""));
    assert!(workspace.contains("zen-agent-tui-app = { path = \"crates/zen-agent-tui-app\" }"));

    let tui_manifest = read(root.join("bins/zen-agent-tui/Cargo.toml"));
    assert!(tui_manifest.contains("zen-agent-tui-app.workspace = true"));

    let app_manifest = read(crate_dir.join("Cargo.toml"));
    for forbidden in [
        "zen-agent-proto",
        "zen-agent-service",
        "zen-agent-app =",
        "zen-agent-adapters",
        "zen-agent-core",
        "zen-agent-cli =",
        "zen-agent-tui =",
        "tonic",
    ] {
        assert!(
            !app_manifest.contains(forbidden),
            "new TUI app manifest must not contain forbidden dependency {forbidden}"
        );
    }
}
