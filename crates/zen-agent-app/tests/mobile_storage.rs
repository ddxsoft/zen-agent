use serde_json::json;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore;
use zen_agent_app::mobile_access::storage::{
    canonical_tool_input_digest, resolve_artifact_context,
};
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_access::AccessStorePort;
fn binding() -> ToolBinding {
    serde_json::from_value(json!({"id":"echo","revision":"v1","server_id":"fixture","raw_tool_name":"echo","input_schema":{"path":"schema.json","pointer":"/input","sha256":"0".repeat(64)},"output_schema":{"path":"schema.json","pointer":"/output","sha256":"1".repeat(64)},"content_kind":"echo","request_id_pointer":"/request_id","version_assertions":[],"max_mcp_result_bytes":24576,"max_executor_bytes":65536})).unwrap()
}
#[test]
fn input_digest_binds_contract_and_values_but_not_request_id_or_object_order() {
    let b = binding();
    let first: serde_json::Value = serde_json::from_str(
        r#"{"a":{"z":1,"b":2},"array":[1,2],"request_id":"one","value":0.9741978540146911}"#,
    )
    .unwrap();
    let second: serde_json::Value = serde_json::from_str(
        r#"{"request_id":"two","value":0.9741978540146911,"array":[1,2],"a":{"b":2,"z":1}}"#,
    )
    .unwrap();
    let d = canonical_tool_input_digest(&b, &first).unwrap();
    assert_eq!(d, canonical_tool_input_digest(&b, &second).unwrap());
    let mut changed = first.clone();
    changed["array"] = json!([2, 1]);
    assert_ne!(d, canonical_tool_input_digest(&b, &changed).unwrap());
    changed = first.clone();
    changed["value"] = json!(0.974197854014691);
    assert_ne!(d, canonical_tool_input_digest(&b, &changed).unwrap());
    let mut newer = b.clone();
    newer.revision = "v2".into();
    assert_ne!(d, canonical_tool_input_digest(&newer, &first).unwrap());
    newer = b.clone();
    newer.output_schema.sha256 = "2".repeat(64);
    assert_ne!(d, canonical_tool_input_digest(&newer, &first).unwrap());
}
#[tokio::test]
async fn context_uses_owned_immutable_artifacts_and_enforces_total_budget() {
    let dir = tempfile::tempdir().unwrap();
    let s = Arc::new(
        SqliteAccessStore::connect(&dir.path().join("access.sqlite3"))
            .await
            .unwrap(),
    );
    let a = OwnerKey::new("https://issuer.test", "a", "instance").unwrap();
    let other = OwnerKey::new("https://issuer.test", "b", "instance").unwrap();
    let v = VerifiedToolResult {
        payload: json!({"text":"x".repeat(9000)}),
        schema_digest: "1".repeat(64),
        binding_revision: "v1".into(),
        mcp_bytes: 19000,
        executor_bytes: 22000,
    };
    let r = s
        .commit_receipt(&a, &binding(), "r", "digest", &v)
        .await
        .unwrap();
    let art = s
        .save_artifact(&a, &r.id, Some("saved"), OffsetDateTime::now_utc())
        .await
        .unwrap()
        .artifact;
    let refs = vec![ArtifactRef {
        artifact_id: art.id.clone(),
    }];
    let context = resolve_artifact_context(s.as_ref(), &a, &refs)
        .await
        .unwrap();
    assert!(context.json.contains(&art.id));
    assert!(!context.json.contains("https://issuer.test"));
    assert!(!context.json.contains("instance"));
    assert_eq!(
        resolve_artifact_context(s.as_ref(), &other, &refs)
            .await
            .unwrap_err()
            .status,
        404
    );
    let too_big = vec![
        ArtifactRef {
            artifact_id: art.id
        };
        8
    ];
    assert_eq!(
        resolve_artifact_context(s.as_ref(), &a, &too_big)
            .await
            .unwrap_err()
            .status,
        413
    );
    assert_eq!(
        resolve_artifact_context(s.as_ref(), &a, &vec![refs[0].clone(); 9])
            .await
            .unwrap_err()
            .status,
        422
    );
}
