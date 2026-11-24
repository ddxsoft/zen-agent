use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

struct WorkspaceGraph {
    packages: HashMap<String, String>,
    workspace_by_name: HashMap<String, String>,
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
