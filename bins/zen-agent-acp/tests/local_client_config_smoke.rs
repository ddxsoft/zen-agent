use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const EXAMPLE_PATH: &str = "integrations/acp/zed.external-agent.example.json";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example() -> Value {
    let path = workspace_root().join(EXAMPLE_PATH);
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&raw).expect("parse Zed external-agent example")
}

#[test]
fn zed_example_is_the_exact_local_custom_agent_contract() {
    let example = example();
    let servers = example["agent_servers"]
        .as_object()
        .expect("agent_servers object");
    assert_eq!(servers.len(), 1);

    let agent = servers.get("zen-agent").expect("zen-agent entry");
    assert_eq!(agent["type"], json!("custom"));
    assert_eq!(agent["command"], json!("zen-agent-acp"));
    assert_eq!(
        agent["args"],
        json!(["--endpoint", "http://127.0.0.1:50051"])
    );
    assert_eq!(agent["env"], json!({}));
    assert_eq!(agent.as_object().expect("agent object").len(), 4);
}
