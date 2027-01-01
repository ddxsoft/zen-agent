//! Contract-parity test ensuring `docs/contracts/workbench-v1.openapi.json`
//! stays 1:1 synchronized with `zen_agent_http::workbench::WORKBENCH_V1_OPERATIONS`
//! (55 distinct paths / 63 `(method, path)` operations) and documents the
//! canonical error envelope, SSE event envelope, stop_directive categories,
//! and wakeup_disposition values.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::Value;
use zen_agent_http::workbench::WORKBENCH_V1_OPERATIONS;

fn openapi_path_to_axum(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut chars = path.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            out.push(':');
            for inner in chars.by_ref() {
                if inner == '}' {
                    break;
                }
                out.push(inner);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[test]
fn workbench_openapi_matches_router_operations_1_to_1() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let contract_path = manifest_dir
        .join("../..")
        .join("docs/contracts/workbench-v1.openapi.json");
    let raw = std::fs::read_to_string(&contract_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", contract_path.display()));
    let doc: Value = serde_json::from_str(&raw).expect("valid OpenAPI 3.1 JSON");

    assert_eq!(doc["openapi"], "3.1.0");
    assert_eq!(doc["info"]["x-schema-version"], "zen.workbench/v1");

    let paths = doc["paths"]
        .as_object()
        .expect("OpenAPI document must define paths object");
    let mut spec_ops: BTreeSet<(String, String)> = BTreeSet::new();
    let mut spec_paths: BTreeSet<String> = BTreeSet::new();
    for (raw_path, item) in paths {
        let axum_path = openapi_path_to_axum(raw_path);
        spec_paths.insert(axum_path.clone());
        let methods = item.as_object().expect("path item must be an object");
        for method in ["get", "post", "put", "delete", "patch"] {
            if methods.contains_key(method) {
                spec_ops.insert((method.to_ascii_uppercase(), axum_path.clone()));
            }
        }
    }

    let router_ops: BTreeSet<(String, String)> = WORKBENCH_V1_OPERATIONS
        .iter()
        .map(|(method, path)| (method.to_ascii_uppercase(), (*path).to_owned()))
        .collect();
    let router_paths: BTreeSet<String> = WORKBENCH_V1_OPERATIONS
        .iter()
        .map(|(_, path)| (*path).to_owned())
        .collect();

    assert_eq!(
        router_paths.len(),
        55,
        "expected 55 distinct workbench paths"
    );
    assert_eq!(router_ops.len(), 63, "expected 63 workbench operations");
    assert_eq!(
        spec_paths.len(),
        55,
        "OpenAPI must define 55 distinct paths"
    );
    assert_eq!(spec_ops.len(), 63, "OpenAPI must define 63 operations");
    assert_eq!(
        spec_ops, router_ops,
        "OpenAPI operations drifted from WORKBENCH_V1_OPERATIONS"
    );

    let schemas = doc["components"]["schemas"]
        .as_object()
        .expect("components.schemas must exist");
    for required_schema in [
        "WorkbenchErrorEnvelope",
        "WorkbenchEventEnvelope",
        "McpServerSnapshot",
        "McpServerCheckResponse",
        "McpRevokeServerGrantsResponse",
        "McpRevokeToolGrantResponse",
        "ProviderProfileUpsertRequest",
        "ProviderProfileUpsertResponse",
        "ProviderProfileDeleteResponse",
        "ProviderProfileTestResponse",
        "ZenKbConfigUpdateRequest",
        "ZenKbConfigResponse",
        "ZenKbTestResponse",
        "ZenKbCollectionsResponse",
        "WebSearchConfigUpdateRequest",
        "WebSearchConfigResponse",
        "WebSearchTestResponse",
        "SkillsConfigUpdateRequest",
        "SkillsConfigResponse",
        "McpHeaderEnvBinding",
        "McpServerConfigView",
        "McpServerConfigUpsertRequest",
        "McpServerConfigResponse",
        "McpServerConfigDeleteResponse",
    ] {
        assert!(
            schemas.contains_key(required_schema),
            "missing required schema {required_schema}"
        );
    }
    let cap_features = schemas["CapabilitiesResponse"]["properties"]["features"]["properties"]
        .as_object()
        .expect("CapabilitiesResponse.features.properties");
    assert_eq!(cap_features["session_context_read"]["type"], "boolean");
    assert!(paths.contains_key("/api/workbench/v1/sessions/{id}/context"));
    let context = &schemas["SessionContext"];
    assert_eq!(context["additionalProperties"], false);
    assert_eq!(context["required"].as_array().unwrap().len(), 8);
    assert_eq!(context["properties"].as_object().unwrap().len(), 8);
    let reasons = &context["properties"]["drop_reasons"]["items"]["properties"]["reason"]["enum"];
    assert!(reasons
        .as_array()
        .unwrap()
        .iter()
        .all(|reason| { zen_agent_domain::context_drop_reason(reason.as_str().unwrap()) }));
    assert_eq!(
        context["properties"]["source_units"]["propertyNames"]["enum"]
            .as_array()
            .unwrap()
            .len(),
        12
    );
    assert!(cap_features.contains_key("mcp_remote_write"));
    assert!(cap_features.contains_key("mcp_controls"));
    assert!(cap_features.contains_key("provider_config_write"));
    assert!(cap_features.contains_key("zenkb_config"));
    assert!(cap_features.contains_key("web_search_config"));
    assert!(cap_features.contains_key("skills_config_write"));
    assert!(cap_features.contains_key("mcp_config_write"));

    let approval_props = schemas["ApprovalCard"]["properties"]
        .as_object()
        .expect("ApprovalCard.properties");
    assert!(approval_props.contains_key("mcp_risk_class"));
    assert!(approval_props.contains_key("mcp_network_scope"));

    let stop_categories: BTreeSet<&str> = schemas["StopDirectiveCategory"]["enum"]
        .as_array()
        .expect("StopDirectiveCategory.enum")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        stop_categories,
        BTreeSet::from([
            "outcome_unknown",
            "approval_required",
            "version_conflict",
            "write_ambiguous",
            "unresolved_operation",
            "blocker_stop",
        ])
    );

    let wakeup: BTreeSet<&str> = schemas["WakeupDisposition"]["enum"]
        .as_array()
        .expect("WakeupDisposition.enum")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        wakeup,
        BTreeSet::from(["notified", "auto_resumed", "suppressed"])
    );

    let lowered = raw.to_ascii_lowercase();
    for forbidden in ["tyagent-os", "animation-agent", "storyboard"] {
        assert!(
            !lowered.contains(forbidden),
            "workbench-v1.openapi.json must not contain downstream literal {forbidden:?}"
        );
    }
    let words: BTreeSet<&str> = lowered
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .collect();
    for forbidden_word in ["shot", "scene"] {
        assert!(
            !words.contains(forbidden_word),
            "workbench-v1.openapi.json must not contain downstream word {forbidden_word:?}"
        );
    }
}
