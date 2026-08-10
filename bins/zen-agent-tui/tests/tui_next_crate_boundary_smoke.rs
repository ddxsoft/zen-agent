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
    let (normal_manifest, dev_dependencies) = app_manifest
        .split_once("[dev-dependencies]")
        .expect("new TUI app manifest must separate dev-only dependencies");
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
            !normal_manifest.contains(forbidden),
            "new TUI app normal manifest must not contain forbidden dependency {forbidden}"
        );
    }
    assert!(dev_dependencies.contains("zen-agent-proto"));
    assert!(dev_dependencies.contains("tonic.workspace = true"));
}

#[test]
fn binary_dispatches_next_preview_without_embedding_app_internals() {
    let root = workspace_root();
    let main = read(root.join("bins/zen-agent-tui/src/main.rs"));
    let launch = read(root.join("bins/zen-agent-tui/src/launch.rs"));
    assert!(main.contains("UiModeArg::Next"));
    assert!(main.contains("zen_agent_tui::launch(cli.into_launch_request()).await"));
    assert!(launch.contains("zen_agent_tui_app::run_preview"));
    assert!(launch.contains("zen_agent_tui_app::PreviewConfig"));
    assert!(launch.contains("resolve_launch_mode"));

    for forbidden in [
        "TerminalGuard",
        "enable_raw_mode",
        "EnterAlternateScreen",
        "Terminal::new",
    ] {
        assert!(
            !main.contains(forbidden),
            "binary main must not embed preview terminal internals: {forbidden}"
        );
    }
}
