use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

struct WorkspaceGraph {
    packages: HashMap<String, String>,
    workspace_by_name: HashMap<String, String>,
    workspace_manifest_paths: HashMap<String, String>,
    prod_deps: HashMap<String, Vec<String>>,
}

impl WorkspaceGraph {
    fn load(workspace: &Path) -> Self {
        let output = Command::new(env!("CARGO"))
            .current_dir(workspace)
            .args(["metadata", "--locked", "--format-version", "1"])
            .output()
            .expect("run cargo metadata");
        assert!(
            output.status.success(),
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("parse cargo metadata json");

        let packages: HashMap<String, String> = metadata["packages"]
            .as_array()
            .expect("packages array")
            .iter()
            .map(|p| {
                (
                    p["id"].as_str().expect("package id").to_owned(),
                    p["name"].as_str().expect("package name").to_owned(),
                )
            })
            .collect();

        let manifest_by_id: HashMap<String, String> = metadata["packages"]
            .as_array()
            .expect("packages array")
            .iter()
            .map(|p| {
                (
                    p["id"].as_str().expect("package id").to_owned(),
                    p["manifest_path"]
                        .as_str()
                        .expect("manifest_path")
                        .replace('\\', "/"),
                )
            })
            .collect();

        let workspace_by_name: HashMap<String, String> = metadata["workspace_members"]
            .as_array()
            .expect("workspace_members array")
            .iter()
            .map(|id| {
                let id = id.as_str().expect("member id").to_owned();
                let name = packages[&id].clone();
                (name, id)
            })
            .collect();

        let workspace_manifest_paths: HashMap<String, String> = workspace_by_name
            .iter()
            .map(|(name, id)| (name.clone(), manifest_by_id[id].clone()))
            .collect();

        let prod_deps: HashMap<String, Vec<String>> = metadata["resolve"]["nodes"]
            .as_array()
            .expect("resolve.nodes array")
            .iter()
            .map(|node| {
                let id = node["id"].as_str().expect("node id").to_owned();
                let deps = node["deps"]
                    .as_array()
                    .expect("node deps")
                    .iter()
                    .filter(|dep| {
                        dep["dep_kinds"].as_array().is_some_and(|kinds| {
                            kinds
                                .iter()
                                .any(|k| k["kind"].is_null() || k["kind"].as_str() == Some("build"))
                        })
                    })
                    .map(|dep| dep["pkg"].as_str().expect("dep pkg id").to_owned())
                    .collect();
                (id, deps)
            })
            .collect();

        Self {
            packages,
            workspace_by_name,
            workspace_manifest_paths,
            prod_deps,
        }
    }

    fn transitive_prod_dependencies(&self, root_package_name: &str) -> HashSet<&str> {
        let root_id = self
            .workspace_by_name
            .get(root_package_name)
            .unwrap_or_else(|| panic!("missing workspace member `{root_package_name}`"));
        let mut stack = vec![root_id.as_str()];
        let mut visited_ids = HashSet::new();
        let mut names = HashSet::new();

        while let Some(id) = stack.pop() {
            if visited_ids.insert(id) {
                if id != root_id.as_str() {
                    names.insert(self.packages[id].as_str());
                }
                if let Some(children) = self.prod_deps.get(id) {
                    stack.extend(children.iter().map(String::as_str));
                }
            }
        }
        names
    }
}

#[test]
fn zen_team_has_zero_personal_desktop_or_client_dependencies() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let graph = WorkspaceGraph::load(&workspace);
    let deps = graph.transitive_prod_dependencies("zen-team");

    for forbidden in [
        "zen-personal",
        "zen-agent-cli",
        "zen-agent-tui",
        "zen-agent-tui-app",
        "zen-agent-presentation",
        "zen-agent-acp",
        "zen-agent-client",
        "ratatui",
        "crossterm",
        "syntect",
        "pulldown-cmark",
        "portable-pty",
        "agent-client-protocol",
    ] {
        assert!(
            !deps.contains(forbidden),
            "zen-team production dependency graph must not pull in `{forbidden}`"
        );
    }

    for required_core in [
        "zen-agent-service",
        "zen-agent-app",
        "zen-agent-adapters",
        "zen-agent-domain",
        "zen-agent-ports",
        "zen-agent-core",
        "zen-agent-context",
        "zen-agent-runtime-query",
        "zen-agent-scheduler",
    ] {
        assert!(
            deps.contains(required_core),
            "zen-team must share core crate `{required_core}`"
        );
    }
}

#[test]
fn zen_personal_and_lightweight_clients_respect_edition_isolation() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let graph = WorkspaceGraph::load(&workspace);

    let personal_deps = graph.transitive_prod_dependencies("zen-personal");
    for forbidden in [
        "zen-team",
        "zen-agent-cli",
        "zen-agent-tui",
        "zen-agent-tui-app",
        "zen-agent-presentation",
        "zen-agent-acp",
        "zen-agent-client",
    ] {
        assert!(
            !personal_deps.contains(forbidden),
            "zen-personal daemon must not pull in `{forbidden}`"
        );
    }
    for required_core in [
        "zen-agent-service",
        "zen-agent-app",
        "zen-agent-adapters",
        "zen-agent-domain",
        "zen-agent-ports",
        "zen-agent-core",
    ] {
        assert!(
            personal_deps.contains(required_core),
            "zen-personal must share core crate `{required_core}`"
        );
    }

    for light_client in [
        "zen-agent-cli",
        "zen-agent-tui",
        "zen-agent-acp",
        "zen-agent-client",
    ] {
        let client_deps = graph.transitive_prod_dependencies(light_client);
        for forbidden_backend in [
            "zen-team",
            "zen-personal",
            "zen-agent-service",
            "zen-agent-app",
            "zen-agent-adapters",
        ] {
            assert!(
                !client_deps.contains(forbidden_backend),
                "lightweight personal client `{light_client}` must not depend on `{forbidden_backend}`"
            );
        }
    }
}

#[test]
fn no_library_crate_under_crates_depends_on_any_package_under_bins() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let graph = WorkspaceGraph::load(&workspace);

    let bin_packages: HashSet<&str> = graph
        .workspace_manifest_paths
        .iter()
        .filter(|(_, path)| path.contains("/bins/"))
        .map(|(name, _)| name.as_str())
        .collect();
    assert!(!bin_packages.is_empty(), "expected workspace bins packages");

    for (name, path) in &graph.workspace_manifest_paths {
        if !path.contains("/crates/") {
            continue;
        }
        let deps = graph.transitive_prod_dependencies(name);
        for bin_pkg in &bin_packages {
            assert!(
                !deps.contains(bin_pkg),
                "library crate `{name}` under crates/ must not depend on bin package `{bin_pkg}`"
            );
        }
    }
}

fn cargo_tree_feature_map(package: &str) -> std::collections::BTreeMap<String, HashSet<String>> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO"))
        .current_dir(&workspace)
        .args([
            "tree",
            "--locked",
            "-p",
            package,
            "--edges",
            "normal,build",
            "--prefix",
            "none",
            "--format",
            "{p} [{f}]",
        ])
        .output()
        .expect("run cargo tree");
    assert!(
        output.status.success(),
        "cargo tree -p {package} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut map: std::collections::BTreeMap<String, HashSet<String>> =
        std::collections::BTreeMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Some(pkg) = line.split_whitespace().next() else {
            continue;
        };
        let entry = map.entry(pkg.to_owned()).or_default();
        if let (Some(start), Some(end)) = (line.rfind('['), line.rfind(']')) {
            if end > start + 1 {
                for feat in line[start + 1..end].split(',') {
                    let trimmed = feat.trim();
                    if !trimmed.is_empty() {
                        entry.insert(trimmed.to_owned());
                    }
                }
            }
        }
    }
    map
}

#[test]
fn zen_team_standalone_feature_tree_excludes_desktop_keyring_and_windows_sys() {
    let tree = cargo_tree_feature_map("zen-team");

    for forbidden in [
        "keyring",
        "keyring-core",
        "zbus",
        "zbus-secret-service-keyring-store",
        "secret-service",
        "ratatui",
        "crossterm",
        "syntect",
        "portable-pty",
        "agent-client-protocol",
    ] {
        assert!(
            !tree.contains_key(forbidden),
            "zen-team standalone dependency tree must not include `{forbidden}`"
        );
    }

    if !cfg!(windows) {
        assert!(
            !tree.contains_key("windows-sys"),
            "zen-team non-Windows dependency tree must not include `windows-sys`"
        );
    }

    let adapters_features = tree
        .get("zen-agent-adapters")
        .expect("zen-team depends on zen-agent-adapters");
    assert!(
        !adapters_features.contains("desktop-keyring"),
        "zen-team must not activate zen-agent-adapters/desktop-keyring: {adapters_features:?}"
    );
    assert!(
        !adapters_features.contains("windows-platform"),
        "zen-team must not activate zen-agent-adapters/windows-platform: {adapters_features:?}"
    );

    let http_features = tree
        .get("zen-agent-http")
        .expect("zen-team depends on zen-agent-http");
    assert!(
        http_features.contains("team-http") && !http_features.contains("personal-http"),
        "zen-team must activate only team-http on zen-agent-http: {http_features:?}"
    );

    let service_features = tree
        .get("zen-agent-service")
        .expect("zen-team depends on zen-agent-service");
    assert!(
        service_features.contains("edition-team") && !service_features.contains("edition-personal"),
        "zen-team must activate only edition-team on zen-agent-service: {service_features:?}"
    );
}

#[test]
fn zen_personal_standalone_feature_tree_excludes_team_only_features_and_crates() {
    let tree = cargo_tree_feature_map("zen-personal");

    for forbidden in ["zen-team", "zen-agent-channel-composition"] {
        assert!(
            !tree.contains_key(forbidden),
            "zen-personal standalone dependency tree must not include `{forbidden}`"
        );
    }

    let http_features = tree
        .get("zen-agent-http")
        .expect("zen-personal depends on zen-agent-http");
    assert!(
        http_features.contains("personal-http") && !http_features.contains("team-http"),
        "zen-personal must activate only personal-http on zen-agent-http: {http_features:?}"
    );

    let service_features = tree
        .get("zen-agent-service")
        .expect("zen-personal depends on zen-agent-service");
    assert!(
        service_features.contains("edition-personal")
            && !service_features.contains("edition-team"),
        "zen-personal must activate only edition-personal on zen-agent-service: {service_features:?}"
    );
}
