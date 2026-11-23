use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;

#[test]
fn business_crates_do_not_depend_on_runtime_composition() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert_independent(
        &workspace,
        &[
            "zen-agent-runtime-query",
            "zen-agent-scheduler",
            "zen-agent-context",
        ],
    );
}

fn assert_independent(workspace: &Path, business_packages: &[&str]) {
    let output = Command::new(env!("CARGO"))
        .current_dir(workspace)
        .args([
            "metadata",
            "--locked",
            "--all-features",
            "--format-version",
            "1",
        ])
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let packages: HashMap<_, _> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|package| {
            (
                package["id"].as_str().unwrap(),
                package["name"].as_str().unwrap(),
            )
        })
        .collect();
    let graph: HashMap<_, Vec<_>> = metadata["resolve"]["nodes"]
        .as_array()
        .expect("cargo metadata must include the resolved dependency graph")
        .iter()
        .map(|node| {
            let dependencies = node["deps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|dependency| dependency["pkg"].as_str().unwrap())
                .collect();
            (node["id"].as_str().unwrap(), dependencies)
        })
        .collect();

    for &package in business_packages {
        let root = metadata["workspace_members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap())
            .find(|id| packages[id] == package)
            .unwrap_or_else(|| panic!("missing workspace package {package}"));
        let mut remaining = vec![root];
        let mut visited = HashSet::new();
        while let Some(dependency) = remaining.pop() {
            if visited.insert(dependency) {
                let name = packages[dependency];
                assert!(
                    !matches!(name, "zen-agent-app" | "zen-agent-adapters"),
                    "{package} depends on {name}",
                );
                remaining.extend(graph[dependency].iter().copied());
            }
        }
    }
}

#[test]
#[should_panic(expected = "business depends on zen-agent-app")]
fn dependency_guard_rejects_a_transitive_dependency_through_a_nonmember() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = ['business']\nexclude = ['bridge', 'zen-agent-app']\nresolver = '2'\n").unwrap();
    for (name, dependencies) in [
        (
            "business",
            "relay = { package = 'bridge', path = '../bridge' }",
        ),
        ("bridge", "zen-agent-app = { path = '../zen-agent-app' }"),
        ("zen-agent-app", ""),
    ] {
        let package = root.join(name);
        fs::create_dir_all(package.join("src")).unwrap();
        fs::write(package.join("src/lib.rs"), "").unwrap();
        fs::write(package.join("Cargo.toml"), format!("[package]\nname = '{name}'\nversion = '0.1.0'\nedition = '2021'\n[dependencies]\n{dependencies}\n")).unwrap();
    }
    let output = Command::new(env!("CARGO"))
        .current_dir(root)
        .args(["generate-lockfile", "--offline"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_independent(root, &["business"]);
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
