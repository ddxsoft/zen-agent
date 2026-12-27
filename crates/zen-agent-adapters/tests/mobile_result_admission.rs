use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, sync::Arc};
use tempfile::TempDir;
use zen_agent_adapters::mobile_access::{
    admission::McpResultAdmission,
    bindings::{load_bindings, TrustedBindingRegistry},
};
use zen_agent_domain::mobile_access::ToolBinding;
use zen_agent_ports::{
    mobile_access::{BindingRegistryPort, ResultAdmissionPort},
    ToolExecutionResult,
};
fn input() -> Value {
    json!({"request_id":"r1","release":"v1","left":{"release":"a"},"right":{"release":"b"}})
}
fn payload() -> Value {
    json!({"request_id":"r1","release":"v1","left":{"release":"a"},"right":{"release":"b"},"value":0.9741978540146911,"at":"2026-10-24T00:00:00Z"})
}
fn fixture(error: bool) -> (TempDir, ToolBinding, Arc<TrustedBindingRegistry>) {
    fixture_limits(error, 24576, 65536)
}
fn fixture_limits(
    error: bool,
    max_mcp: usize,
    max_executor: usize,
) -> (TempDir, ToolBinding, Arc<TrustedBindingRegistry>) {
    let d = tempfile::tempdir().unwrap();
    let success = json!({"type":"object","required":["request_id","release","left","right","value","at"],"properties":{"request_id":{"type":"string"},"release":{"type":"string"},"left":{"type":"object"},"right":{"type":"object"},"value":{"type":"number"},"at":{"type":"string","format":"date-time"}},"additionalProperties":false});
    let out = if error {
        json!({"oneOf":[success,{"type":"object","required":["error"],"properties":{"error":{"type":"object","required":["code","request_id","retryable"],"properties":{"code":{"type":"string"},"request_id":{"type":"string"},"retryable":{"type":"boolean"}},"additionalProperties":false}},"additionalProperties":false}]})
    } else {
        success
    };
    let schema = json!({"input":{"type":"object"},"output":out});
    let bytes = serde_json::to_vec(&schema).unwrap();
    fs::write(d.path().join("schema.json"), &bytes).unwrap();
    let sha = format!("{:x}", Sha256::digest(&bytes));
    let reference = |pointer| json!({"path":"schema.json","pointer":pointer,"sha256":sha});
    let binding = json!({"id":"echo","revision":"v1","server_id":"fixture","raw_tool_name":"echo","input_schema":reference("/input"),"output_schema":reference("/output"),"content_kind":"echo","request_id_pointer":"/request_id","version_assertions":[{"output_pointer":"/release","expected":{"kind":"argument_pointer","pointer":"/release"}},{"output_pointer":"/left/release","expected":{"kind":"argument_pointer","pointer":"/left/release"}},{"output_pointer":"/right/release","expected":{"kind":"argument_pointer","pointer":"/right/release"}}],"max_mcp_result_bytes":max_mcp,"max_executor_bytes":max_executor});
    fs::write(
        d.path().join("bindings.json"),
        serde_json::to_vec(&vec![binding]).unwrap(),
    )
    .unwrap();
    let registry = Arc::new(load_bindings(&d.path().join("bindings.json"), d.path()).unwrap());
    let binding = registry.get("echo").unwrap().unwrap();
    (d, binding, registry)
}
fn mcp(value: Value, error: bool) -> Value {
    json!({"isError":error,"structuredContent":value,"content":[{"type":"text","text":serde_json::to_string(&value).unwrap()}]})
}
fn outer(inner: Value) -> Value {
    let raw = serde_json::to_string(&inner).unwrap();
    json!({"contract_kind":"mcp_tool_output","backend":"mcp","transport":"http","server_id":"fixture","normalized_tool_name":"mcp.fixture.echo","raw_tool_name":"echo","input_bytes":serde_json::to_vec(&input()).unwrap().len(),"original_bytes":raw.len(),"returned_bytes":raw.len(),"truncated":false,"mcp_preview":null,"output_json":raw})
}
fn result(value: Value, failed: bool) -> ToolExecutionResult {
    let raw = serde_json::to_string(&value).unwrap();
    if failed {
        ToolExecutionResult::failed_with_evidence("fixture", raw)
    } else {
        ToolExecutionResult::succeeded(raw)
    }
}
#[test]
fn admission_requires_all_success_layers() {
    let (_d, b, r) = fixture(false);
    let a = McpResultAdmission::new(r);
    assert!(a
        .admit(&b, &input(), &result(outer(mcp(payload(), false)), false))
        .is_ok());
    let mut bad = Vec::new();
    bad.push(result(outer(mcp(payload(), false)), true));
    bad.push(result(outer(mcp(payload(), true)), false));
    for (key, value) in [
        ("truncated", json!(true)),
        ("returned_bytes", json!(1)),
        ("server_id", json!("other")),
        ("raw_tool_name", json!("other")),
        ("normalized_tool_name", json!("mcp.other.echo")),
        ("transport", json!("stdio")),
    ] {
        let mut v = outer(mcp(payload(), false));
        v[key] = value;
        bad.push(result(v, false));
    }
    let mut inner = mcp(payload(), false);
    inner.as_object_mut().unwrap().remove("structuredContent");
    bad.push(result(outer(inner), false));
    let mut inner = mcp(payload(), false);
    inner["content"][0]["text"] = json!("{}");
    bad.push(result(outer(inner), false));
    for (key, value) in [
        ("release", json!("wrong")),
        ("value", json!("not-a-number")),
        ("at", json!("bad-time")),
        ("request_id", json!("wrong-id")),
    ] {
        let mut p = payload();
        p[key] = value;
        bad.push(result(outer(mcp(p, false)), false));
    }
    let mut p = payload();
    p.as_object_mut().unwrap().remove("release");
    bad.push(result(outer(mcp(p, false)), false));
    for (i, r) in bad.iter().enumerate() {
        assert_eq!(
            a.admit(&b, &input(), r).unwrap_err().code,
            "invalid_result",
            "mutation {i}"
        );
    }
}
#[test]
fn admission_preserves_float_and_compares_both_sides() {
    let (_d, b, r) = fixture(false);
    let a = McpResultAdmission::new(r);
    let good = a
        .admit(&b, &input(), &result(outer(mcp(payload(), false)), false))
        .unwrap();
    assert_eq!(
        good.payload["value"].as_f64().unwrap().to_bits(),
        0.9741978540146911_f64.to_bits()
    );
    for side in ["left", "right"] {
        let mut p = payload();
        p[side]["release"] = json!("wrong");
        assert!(a
            .admit(&b, &input(), &result(outer(mcp(p, false)), false))
            .is_err());
    }
}
#[test]
fn coherent_domain_failure_preserves_only_safe_error_identity() {
    let (_d, b, r) = fixture(true);
    let a = McpResultAdmission::new(r);
    let p = json!({"error":{"code":"example_domain_failure","request_id":"r1","retryable":false}});
    let err = a
        .admit(&b, &input(), &result(outer(mcp(p, true)), true))
        .unwrap_err();
    assert_eq!(err.code, "example_domain_failure");
    assert_eq!(err.status, 422);
    let p =
        json!({"error":{"code":"example_domain_failure","request_id":"wrong","retryable":false}});
    assert_eq!(
        a.admit(&b, &input(), &result(outer(mcp(p, true)), true))
            .unwrap_err()
            .code,
        "invalid_result"
    );
}
#[test]
fn complete_layer_budgets_are_enforced_without_truncation() {
    for (mcp_cap, executor_cap) in [(2048, 65536), (24576, 2048)] {
        let (_d, b, r) = fixture_limits(false, mcp_cap, executor_cap);
        let a = McpResultAdmission::new(r);
        let mut p = payload();
        p["left"]["padding"] = json!("x".repeat(2048));
        let output = result(outer(mcp(p, false)), false);
        assert_eq!(
            a.admit(&b, &input(), &output).unwrap_err().code,
            "invalid_result"
        );
    }
}

#[derive(Clone)]
struct FixedExecutor(ToolExecutionResult);
#[async_trait::async_trait]
impl zen_agent_ports::ToolExecutorPort for FixedExecutor {
    async fn execute_tool(
        &self,
        _: zen_agent_ports::ToolExecutionRequest,
    ) -> anyhow::Result<ToolExecutionResult> {
        Ok(self.0.clone())
    }
}
#[tokio::test]
async fn configured_executor_admission_protects_agent_path() {
    use zen_agent_adapters::mobile_access::admission::AdmittingMcpExecutor;
    use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};
    let (_d, b, r) = fixture(false);
    let mut bad = payload();
    bad["release"] = json!("wrong");
    let inner = Arc::new(FixedExecutor(result(outer(mcp(bad, false)), false)));
    let admission = Arc::new(McpResultAdmission::new(r.clone()));
    let executor = AdmittingMcpExecutor::new(inner, r, admission).unwrap();
    let request = ToolExecutionRequest {
        max_result_bytes: None,
        tool_name: b.normalized_tool_name(),
        input_json: input().to_string(),
        context: ToolExecutionContext::test_default(),
        backend: Some(zen_agent_domain::ToolBackend::Mcp),
    };
    let failed = executor.execute_tool(request).await.unwrap();
    assert!(failed.is_failed());
    assert!(!failed.output_json.contains("wrong"));
}
#[tokio::test]
async fn validated_domain_failure_remains_available_for_direct_error_projection() {
    use zen_agent_adapters::mobile_access::admission::AdmittingMcpExecutor;
    use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};
    let (_d, b, r) = fixture(true);
    let payload =
        json!({"error":{"code":"example_domain_failure","request_id":"r1","retryable":false}});
    let inner = Arc::new(FixedExecutor(result(outer(mcp(payload, true)), true)));
    let admission = Arc::new(McpResultAdmission::new(r.clone()));
    let executor = AdmittingMcpExecutor::new(inner, r, admission.clone()).unwrap();
    let output = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: b.normalized_tool_name(),
            input_json: input().to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(zen_agent_domain::ToolBackend::Mcp),
        })
        .await
        .unwrap();
    assert!(output.is_failed());
    assert_eq!(
        admission.admit(&b, &input(), &output).unwrap_err().code,
        "example_domain_failure"
    );
}
