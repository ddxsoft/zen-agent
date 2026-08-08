use std::fs;
use std::path::Path;

#[test]
fn product_manifest_uses_only_approved_tui_dependencies() {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", manifest_path.display()));
    let dependencies = manifest
        .split_once("[dependencies]")
        .map(|(_, remainder)| remainder)
        .and_then(|remainder| remainder.split("\n[").next())
        .expect("manifest must contain a normal [dependencies] section");

    for required in [
        "anyhow.workspace = true",
        "crossterm.workspace = true",
        "ratatui.workspace = true",
        "zen-agent-client.workspace = true",
        "zen-agent-presentation.workspace = true",
    ] {
        assert!(
            dependencies.contains(required),
            "missing dependency {required}"
        );
    }

    let bounded_runtime_dependency =
        r#"tokio = { workspace = true, features = ["macros", "rt", "sync", "time"] }"#;
    assert!(
        dependencies.contains(bounded_runtime_dependency),
        "missing dependency {bounded_runtime_dependency}"
    );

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
            !dependencies.contains(forbidden),
            "normal dependencies contain forbidden dependency {forbidden}"
        );
    }
}
