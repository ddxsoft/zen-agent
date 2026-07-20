use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const CONTRACT: &str = include_str!("fixtures/v0_15_3/compatibility_contract.json");

fn contract() -> Value {
    serde_json::from_str(CONTRACT).expect("parse v0.15.3 compatibility contract")
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_workspace(path: &str) -> String {
    fs::read_to_string(workspace_root().join(path))
        .unwrap_or_else(|error| panic!("read {path}: {error}"))
}

#[test]
fn m1_locks_acp_wire_sdk_and_schema() {
    let contract = contract();

    assert_eq!(contract["release"], json!("v0.15.3-m1"));
    assert_eq!(contract["wire"]["protocolVersion"], json!(1));
    assert_eq!(
        contract["wire"]["sdk"],
        json!("agent-client-protocol@1.2.0")
    );
    assert_eq!(
        contract["wire"]["schema"],
        json!("agent-client-protocol-schema@1.4.0")
    );

    assert!(read_workspace("Cargo.toml").contains(r#"agent-client-protocol = "=1.2.0""#));
    assert!(read_workspace("bins/zen-agent-acp/Cargo.toml")
        .contains("agent-client-protocol.workspace = true"));

    let lock = read_workspace("Cargo.lock");
    assert!(lock.contains("name = \"agent-client-protocol\"\nversion = \"1.2.0\""));
    assert!(lock.contains("name = \"agent-client-protocol-schema\"\nversion = \"1.4.0\""));
}
