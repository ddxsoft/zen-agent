use std::fs;
use std::path::{Path, PathBuf};

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    fs::read_to_string(crate_root().join(rel)).unwrap_or_else(|error| {
        panic!("failed to read {rel}: {error}");
    })
}

fn append_rust_sources(dir: &Path, blob: &mut String) {
    for entry in fs::read_dir(dir).unwrap_or_else(|error| {
        panic!("failed to read {}: {error}", dir.display());
    }) {
        let path = entry.expect("source directory entry").path();
        if path.is_dir() {
            append_rust_sources(&path, blob);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            blob.push_str(&fs::read_to_string(&path).expect("Rust source must be readable"));
            blob.push('\n');
        }
    }
}

#[test]
fn cargo_toml_allows_only_approved_direct_deps() {
    let manifest = read("Cargo.toml");
    for forbidden in [
        "ratatui",
        "crossterm",
        "tokio",
        "tonic",
        "zen-agent-proto",
        "zen-agent-app",
        "zen-agent-adapters",
        "zen-agent-service",
    ] {
        assert!(
            !manifest.contains(forbidden),
            "forbidden direct dependency marker `{forbidden}` in Cargo.toml"
        );
    }
    for required in ["zen-agent-client", "serde", "serde_json", "sha2"] {
        assert!(
            manifest.contains(required),
            "required direct dependency `{required}` missing from Cargo.toml"
        );
    }
}

#[test]
fn source_tree_has_no_forbidden_imports_or_client_rpc_calls() {
    let mut blob = String::new();
    append_rust_sources(&crate_root().join("src"), &mut blob);

    for forbidden in [
        "ratatui::",
        "crossterm::",
        "tokio::",
        "tonic::",
        "zen_agent_proto::",
        "zen_agent_app::",
        "zen_agent_adapters::",
        "std::fs::",
        "std::net::",
        "tokio::fs",
        "tokio::net",
    ] {
        assert!(
            !blob.contains(forbidden),
            "forbidden import/API `{forbidden}` in presentation src"
        );
    }
    for rpc in [
        "Client::connect",
        ".connect(",
        "watch_chat_runtime_events",
        "watch_session_events",
        "submit_prompt",
        "probe_service",
    ] {
        assert!(
            !blob.contains(rpc),
            "presentation must not call client RPC `{rpc}`"
        );
    }
}
