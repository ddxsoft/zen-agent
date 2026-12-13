use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use tempfile::TempDir;
use zen_agent_adapters::mobile_access::bindings::load_bindings;
use zen_agent_ports::{mobile_access::BindingRegistryPort, McpToolDescriptor};

fn fixture(schema: Value) -> (TempDir, Value) {
    let dir = tempfile::tempdir().unwrap();
    let bytes = serde_json::to_vec(&schema).unwrap();
    fs::write(dir.path().join("schema.json"), &bytes).unwrap();
    let reference =
        json!({"path":"schema.json","pointer":"","sha256":format!("{:x}",Sha256::digest(&bytes))});
    let b = json!({"id":"echo","revision":"v1","server_id":"fixture","raw_tool_name":"echo","input_schema":reference,"output_schema":reference,"content_kind":"echo","request_id_pointer":"/request_id","version_assertions":[],"max_mcp_result_bytes":24576,"max_executor_bytes":65536});
    (dir, b)
}
fn save(dir: &TempDir, b: &Value) {
    fs::write(
        dir.path().join("bindings.json"),
        serde_json::to_vec(&vec![b]).unwrap(),
    )
    .unwrap();
}
#[test]
fn binding_rejects_external_refs_and_stale_digests() {
    for schema in [
        json!({"$ref":"https://attacker.invalid/schema"}),
        json!({"$ref":"file:///etc/passwd"}),
        json!({"$ref":"../outside.json"}),
    ] {
        let (d, b) = fixture(schema);
        save(&d, &b);
        assert!(load_bindings(&d.path().join("bindings.json"), d.path()).is_err());
    }
    let (d, mut b) = fixture(json!({"type":"object"}));
    b["output_schema"]["sha256"] = json!("0".repeat(64));
    save(&d, &b);
    assert!(load_bindings(&d.path().join("bindings.json"), d.path()).is_err());
}
#[test]
fn binding_requires_exact_registered_readonly_tool() {
    let (d, b) = fixture(json!({"type":"object"}));
    save(&d, &b);
    let r = load_bindings(&d.path().join("bindings.json"), d.path()).unwrap();
    assert_eq!(r.list().unwrap().len(), 1);
    let mut tool = McpToolDescriptor {
        name: "echo".into(),
        description: "echo".into(),
        input_schema_json: "{\"type\":\"object\"}".into(),
        read_only: true,
        read_only_hint: None,
    };
    r.validate_catalog("fixture", &[tool.clone()]).unwrap();
    tool.read_only = false;
    assert!(r.validate_catalog("fixture", &[tool.clone()]).is_err());
    tool.read_only = true;
    tool.name = "other".into();
    assert!(r.validate_catalog("fixture", &[tool]).is_err());
    assert!(r.validate_catalog("wrong", &[]).is_err());
}
#[test]
fn duplicate_ids_symlink_escape_and_invalid_schema_are_rejected() {
    let (d, b) = fixture(json!({"type":"object"}));
    fs::write(
        d.path().join("bindings.json"),
        serde_json::to_vec(&vec![&b, &b]).unwrap(),
    )
    .unwrap();
    assert!(load_bindings(&d.path().join("bindings.json"), d.path()).is_err());
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("schema.json"), "{}").unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("schema.json"),
            d.path().join("escape.json"),
        )
        .unwrap();
        let mut bad = b.clone();
        bad["input_schema"]["path"] = json!("escape.json");
        save(&d, &bad);
        assert!(load_bindings(&d.path().join("bindings.json"), d.path()).is_err());
    }
    let (d, b) = fixture(json!({"type":42}));
    save(&d, &b);
    assert!(load_bindings(&d.path().join("bindings.json"), d.path()).is_err());
}
#[test]
fn local_references_compile_with_format_assertions() {
    let (d, b) = fixture(json!({"type":"object","properties":{"at":{"$ref":"time.json"}}}));
    fs::write(
        d.path().join("time.json"),
        r#"{"type":"string","format":"date-time"}"#,
    )
    .unwrap();
    save(&d, &b);
    let r = load_bindings(&d.path().join("bindings.json"), d.path()).unwrap();
    assert!(r
        .input_validator("echo")
        .unwrap()
        .is_valid(&json!({"at":"2026-10-24T00:00:00Z"})));
    assert!(!r
        .input_validator("echo")
        .unwrap()
        .is_valid(&json!({"at":"not-a-time"})));
}
