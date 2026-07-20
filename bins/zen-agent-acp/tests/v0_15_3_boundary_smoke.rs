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

#[test]
fn m1_supported_surface_matches_production_and_evidence() {
    let contract = contract();

    assert_eq!(
        contract["supported"]["requests"],
        json!(["initialize", "session/new", "session/prompt"])
    );
    assert_eq!(
        contract["supported"]["notifications"],
        json!(["session/cancel"])
    );
    assert_eq!(
        contract["supported"]["serverRequests"],
        json!(["session/request_permission"])
    );
    assert_eq!(
        contract["supported"]["serverNotifications"],
        json!(["session/update"])
    );
    assert_eq!(
        contract["supported"]["inputContent"],
        json!(["text", "resource_link"])
    );
    assert_eq!(
        contract["supported"]["stopReasons"],
        json!(["end_turn", "refusal", "cancelled"])
    );

    let connection = read_workspace("bins/zen-agent-acp/src/connection.rs");
    for marker in [
        "InitializeRequest",
        "NewSessionRequest",
        "PromptRequest",
        "CancelNotification",
        "RequestPermissionRequest",
    ] {
        assert!(connection.contains(marker), "missing ACP marker {marker}");
    }

    let content = read_workspace("bins/zen-agent-acp/src/map/content.rs");
    assert!(content.contains("ContentBlock::Text"));
    assert!(content.contains("ContentBlock::ResourceLink"));

    let tools = read_workspace("bins/zen-agent-acp/src/map/tool_calls.rs");
    assert!(tools.contains("SessionUpdate::ToolCall("));
    assert!(tools.contains("SessionUpdate::ToolCallUpdate"));

    let permission = read_workspace("bins/zen-agent-acp/src/permission.rs");
    assert!(permission.contains("PermissionOptionKind::AllowOnce"));
    assert!(permission.contains("PermissionOptionKind::RejectOnce"));

    let cancel = read_workspace("bins/zen-agent-acp/src/cancel.rs");
    assert!(cancel.contains("turns.cancel_turn(CancelTurnInput"));
    assert!(!cancel.contains("interrupt_session("));

    for value in contract["supported"]["evidence"]
        .as_array()
        .expect("evidence array")
    {
        let path = value.as_str().expect("evidence path");
        assert!(
            workspace_root().join(path).is_file(),
            "missing evidence {path}"
        );
    }
}
