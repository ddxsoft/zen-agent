use std::fs;
use std::path::Path;

#[test]
fn business_crates_do_not_depend_on_runtime_composition() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for package in [
        "zen-agent-runtime-query",
        "zen-agent-scheduler",
        "zen-agent-context",
    ] {
        let manifest = workspace.join("crates").join(package).join("Cargo.toml");
        let source = fs::read_to_string(&manifest)
            .unwrap_or_else(|error| panic!("{}: {error}", manifest.display()));
        for dependency in ["zen-agent-app", "zen-agent-adapters"] {
            assert!(
                !source.contains(dependency),
                "{package} must compile independently of {dependency}",
            );
        }
    }
}

#[test]
fn session_and_task_reads_skip_runtime_boundary_ports() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/boundaries");
    for (boundary, methods) in [
        ("session.rs", ["get_session", "list_sessions"]),
        ("task.rs", ["get_task", "list_tasks"]),
    ] {
        let source = fs::read_to_string(root.join(boundary)).unwrap();
        for method in methods {
            assert!(
                !source.contains(&format!("async fn {method}(")),
                "{method} still passes through {boundary}",
            );
        }
    }
}

#[test]
fn runtime_assembly_has_no_generic_coordinator() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
    assert!(!app.join("coordinator.rs").exists());
    let composition = fs::read_to_string(app.join("composition.rs")).unwrap();
    assert!(!composition.contains("RuntimeCoordinator"));
}
