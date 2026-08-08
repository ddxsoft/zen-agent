use std::fs;
use std::path::Path;

#[test]
fn product_manifest_uses_only_approved_tui_dependencies() {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", manifest_path.display()));
    let (normal_manifest, dev_dependencies) = manifest
        .split_once("[dev-dependencies]")
        .expect("manifest must separate dev-only dependencies");
    let dependencies = normal_manifest
        .split_once("[dependencies]")
        .map(|(_, remainder)| remainder)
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

    for dev_only in [
        "tokio-stream.workspace = true",
        "tonic.workspace = true",
        "zen-agent-proto = { path = \"../zen-agent-proto\" }",
    ] {
        assert!(
            dev_dependencies.contains(dev_only),
            "missing dev-only dependency {dev_only}"
        );
        assert!(
            !normal_manifest.contains(dev_only),
            "dev-only dependency leaked into normal manifest: {dev_only}"
        );
    }
}
