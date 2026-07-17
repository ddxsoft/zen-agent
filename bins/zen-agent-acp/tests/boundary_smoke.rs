use std::{fs, path::Path};

#[test]
fn manifest_uses_only_the_allowed_dependency_direction() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = crate_root.join("../..");
    let own = fs::read_to_string(crate_root.join("Cargo.toml")).expect("read crate manifest");
    let workspace = fs::read_to_string(root.join("Cargo.toml")).expect("read workspace manifest");
    assert!(workspace.contains(r#""bins/zen-agent-acp""#));
    assert!(workspace.contains(r#"agent-client-protocol = "=1.2.0""#));
    assert!(own.contains("agent-client-protocol.workspace = true"));
    assert!(own.contains("zen-agent-client.workspace = true"));
    for forbidden in [
        "zen-agent-domain",
        "zen-agent-app",
        "zen-agent-ports",
        "zen-agent-adapters",
        "sqlx",
        "rusqlite",
        "jsonrpsee",
    ] {
        assert!(
            !own.contains(forbidden),
            "forbidden dependency: {forbidden}"
        );
    }
}

#[test]
fn source_delegates_protocol_io_to_the_sdk() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut source = String::new();
    for entry in fs::read_dir(dir).expect("read src") {
        let path = entry.expect("read entry").path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            source.push_str(&fs::read_to_string(path).expect("read Rust source"));
        }
    }
    for forbidden in [
        "println!(",
        "tokio::io::stdin",
        "tokio::io::stdout",
        "std::io::stdout",
        "BufReader",
        "serde_json::from_reader",
        "serde_json::from_slice",
        "serde_json::from_str",
    ] {
        assert!(
            !source.contains(forbidden),
            "SDK boundary violation: {forbidden}"
        );
    }
}
