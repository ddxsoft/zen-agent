//! Generic external-data probe. Domain payload validation belongs to the caller.
use anyhow::{ensure, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path, sync::Arc, time::Instant};
use zen_agent_adapters::{
    load_mcp_server_configs_from_dir, normalize_mcp_catalog, CredentialDefinition,
    LocalCredentialPool, McpCatalogInput, McpHttpClient, McpHttpServerConfig, McpToolExecutor,
};
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, SandboxProfile, ToolBackend,
    ToolPermissionLevel,
};
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpInvokeToolRequest, McpListToolsRequest,
    ToolExecutionContext, ToolExecutionRequest, ToolExecutionStatus, ToolExecutorPort,
};

#[derive(Debug, Deserialize)]
struct Cases {
    protocol_version: String,
    #[serde(default)]
    observation_only: bool,
    cases: Vec<Case>,
}
#[derive(Debug, Deserialize)]
struct Case {
    case_id: String,
    raw_tool_name: String,
    arguments: Value,
    expected_payload: Option<Value>,
    expected_error_code: Option<String>,
    expected_http_status: Option<u16>,
}
fn parse_cases(raw: &str) -> Result<Cases> {
    let cases: Cases = serde_json::from_str(raw)?;
    ensure!(
        !cases.protocol_version.is_empty() && !cases.cases.is_empty(),
        "empty external cases"
    );
    let mut ids = BTreeSet::new();
    for case in &cases.cases {
        ensure!(
            !case.case_id.is_empty() && ids.insert(case.case_id.clone()),
            "duplicate external case"
        );
        ensure!(
            !case.raw_tool_name.is_empty() && case.arguments.is_object(),
            "invalid case input"
        );
        ensure!(
            usize::from(case.expected_payload.is_some())
                + usize::from(case.expected_error_code.is_some())
                + usize::from(case.expected_http_status.is_some())
                == 1,
            "ambiguous expectation"
        );
    }
    Ok(cases)
}
fn decode_complete_output(raw: &str) -> Result<Value> {
    let outer: Value = serde_json::from_str(raw)?;
    ensure!(
        outer["contract_kind"] == "mcp_tool_output" && outer["truncated"] == false,
        "incomplete executor result"
    );
    let inner: Value = serde_json::from_str(
        outer["output_json"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing inner JSON"))?,
    )?;
    ensure!(
        inner["isError"].is_boolean() && inner["structuredContent"].is_object(),
        "missing structured result"
    );
    let content = inner["content"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("missing text copy"))?;
    ensure!(
        content.len() == 1 && content[0]["type"] == "text",
        "unexpected content"
    );
    let text: Value = serde_json::from_str(
        content[0]["text"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing text"))?,
    )?;
    ensure!(text == inner["structuredContent"], "conflicting text copy");
    Ok(inner)
}

#[test]
fn external_cases_reject_ambiguous_or_duplicate_expectations() {
    for raw in [
        r#"{"protocol_version":"2025-06-18","cases":[]}"#,
        r#"{"protocol_version":"2025-06-18","cases":[{"case_id":"x","raw_tool_name":"echo","arguments":{},"expected_payload":{},"expected_error_code":"oops"}]}"#,
    ] {
        assert!(parse_cases(raw).is_err());
    }
}
#[test]
fn external_cases_load_generic_payloads() -> Result<()> {
    let cases = parse_cases(
        r#"{"protocol_version":"2025-06-18","cases":[{"case_id":"x","raw_tool_name":"echo","arguments":{},"expected_payload":{"value":1}}]}"#,
    )?;
    assert_eq!(
        cases.cases[0].expected_payload.as_ref().unwrap()["value"],
        1
    );
    Ok(())
}
#[test]
fn external_output_requires_complete_structured_content() -> Result<()> {
    let result = json!({"contract_kind":"mcp_tool_output","truncated":false,"output_json":json!({"isError":false,"structuredContent":{"value":1},"content":[{"type":"text","text":"{\"value\":1}"}]}).to_string()});
    assert_eq!(
        decode_complete_output(&result.to_string())?["structuredContent"]["value"],
        1
    );
    let mut bad = result;
    bad["truncated"] = json!(true);
    assert!(decode_complete_output(&bad.to_string()).is_err());
    Ok(())
}

async fn sample_case(
    client: &Arc<McpHttpClient>,
    executor: &McpToolExecutor,
    server_id: &str,
    case: &Case,
    bound: usize,
    observe: bool,
) -> Result<Value> {
    let normalized = format!("mcp.{server_id}.{}", case.raw_tool_name);
    // Executor first: a fresh service/probe process can measure the complete cold chain.
    let started = Instant::now();
    let executed = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: normalized.clone(),
            input_json: case.arguments.to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::Mcp),
        })
        .await;
    let executor_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let direct = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: server_id.into(),
            raw_tool_name: case.raw_tool_name.clone(),
            input_json: case.arguments.to_string(),
            max_result_bytes: bound,
        })
        .await;
    let client_ms = started.elapsed().as_secs_f64() * 1000.0;
    let mut row = json!({"case_id":case.case_id,"raw_tool_name":case.raw_tool_name,
        "executor_ms":executor_ms,"client_ms":client_ms});
    match &executed {
        Ok(result) => {
            row["execution_status"] = json!(if result.is_failed() {
                "failed"
            } else {
                "succeeded"
            });
            row["executor_output"] = serde_json::from_str(&result.output_json)?;
            row["executor_bytes"] = json!(result.output_json.len());
        }
        Err(error) => {
            row["execution_status"] = json!("invoke_error");
            row["executor_error"] = json!(if error.to_string().contains("timeout") {
                "timeout"
            } else {
                "invoke_failed"
            });
        }
    }
    match &direct {
        Ok(result) => {
            row["client_result"] = serde_json::from_str(&result.output_json)?;
            row["client_original_bytes"] = json!(result.original_bytes);
            row["client_returned_bytes"] = json!(result.returned_bytes);
            row["client_truncated"] = json!(result.truncated);
            row["client_is_error"] = json!(result.is_error);
        }
        Err(error) => {
            row["client_error"] = json!(if error.to_string().contains("timeout") {
                "timeout"
            } else {
                "invoke_failed"
            });
        }
    }
    if !observe {
        let direct = direct?;
        let result = executed?;
        ensure!(
            !direct.truncated && direct.original_bytes == direct.returned_bytes,
            "client truncated result"
        );
        let outer = &row["executor_output"];
        let inner = decode_complete_output(&result.output_json)?;
        ensure!(
            outer["transport"] == "http"
                && outer["server_id"] == server_id
                && outer["normalized_tool_name"] == normalized
                && outer["raw_tool_name"] == case.raw_tool_name,
            "wrong executor identity"
        );
        let expected_error = case.expected_error_code.is_some();
        ensure!(
            direct.is_error == expected_error && inner["isError"] == expected_error,
            "unexpected MCP status"
        );
        ensure!(
            matches!(result.status, ToolExecutionStatus::Failed { .. }) == expected_error,
            "unexpected execution status"
        );
        if let Some(expected) = &case.expected_payload {
            ensure!(
                &inner["structuredContent"] == expected,
                "external expected payload mismatch"
            );
        }
        ensure!(
            result.output_json.len() <= 65536,
            "final ToolSpec bound exceeded"
        );
    }
    Ok(row)
}

#[tokio::test]
#[ignore = "requires explicit external configuration and a running MCP server"]
async fn live_external_contract() -> Result<()> {
    let config_dir = std::env::var("ZEN_MCP_EXTERNAL_CONFIG_DIR")?;
    let cases_path = std::env::var("ZEN_MCP_EXTERNAL_CASES")?;
    let report = load_mcp_server_configs_from_dir(Path::new(&config_dir))?;
    ensure!(
        report.errors.is_empty(),
        "external MCP configuration rejected: {:?}",
        report
            .errors
            .iter()
            .map(|e| e.reason_code.as_str())
            .collect::<Vec<_>>()
    );
    let enabled: Vec<_> = report.configs.into_iter().filter(|c| c.enabled).collect();
    ensure!(
        enabled.len() == 1,
        "exactly one external MCP configuration required"
    );
    let config = &enabled[0];
    ensure!(
        config.transport == "http" && config.read_only && !config.operator_attest_read_only,
        "probe requires trusted read-only HTTP configuration"
    );
    ensure!(
        config.allowed_tool_name_prefixes.is_empty() && !config.allowed_tool_names.is_empty(),
        "exact allowlist required"
    );
    let cases = parse_cases(&fs::read_to_string(cases_path)?)?;
    let http_config = McpHttpServerConfig {
        server_id: config.server_id.clone(),
        endpoint_url: config
            .endpoint_url
            .clone()
            .ok_or_else(|| anyhow::anyhow!("missing endpoint"))?,
        header_bindings: config.header_bindings.clone(),
        connect_timeout_secs: config.connect_timeout_secs,
        request_timeout_secs: config.request_timeout_secs,
        tool_execution_timeout_secs: None,
        allow_localhost: None,
        max_response_bytes: config.max_response_bytes,
    };
    let definitions = config
        .credential_definitions
        .iter()
        .map(|c| {
            Ok(CredentialDefinition::env(
                CredentialReference::new(c.credential_ref.clone())?,
                CredentialScope::Mcp,
                CredentialKind::BearerToken,
                c.env_key.clone(),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let missing = McpHttpClient::new(
        vec![http_config.clone()],
        Arc::new(LocalCredentialPool::empty()),
    )?;
    ensure!(
        missing
            .initialize(McpInitializeRequest {
                server_id: config.server_id.clone()
            })
            .await
            .is_err(),
        "missing credential accepted"
    );
    let mut unauth_config = http_config.clone();
    unauth_config.header_bindings.clear();
    let unauth = McpHttpClient::new(vec![unauth_config], Arc::new(LocalCredentialPool::empty()))?;
    ensure!(
        unauth
            .initialize(McpInitializeRequest {
                server_id: config.server_id.clone()
            })
            .await
            .is_err(),
        "unauthorized HTTP initialize accepted"
    );
    let client = Arc::new(McpHttpClient::new(
        vec![http_config],
        Arc::new(LocalCredentialPool::new(definitions)),
    )?);
    let init = client
        .initialize(McpInitializeRequest {
            server_id: config.server_id.clone(),
        })
        .await?;
    ensure!(init.state == "ready", "initialize not ready");
    ensure!(
        init.message
            .ends_with(&format!("protocol_version={}", cases.protocol_version)),
        "unexpected selected protocol"
    );
    let descriptors = client
        .list_tools(McpListToolsRequest {
            server_id: config.server_id.clone(),
        })
        .await?;
    let discovered: BTreeSet<_> = descriptors.iter().map(|t| t.name.clone()).collect();
    let allowed: BTreeSet<_> = config.allowed_tool_names.iter().cloned().collect();
    ensure!(
        discovered == allowed && descriptors.iter().all(|d| d.read_only),
        "discovery exceeds trusted allowlist"
    );
    let normalized = normalize_mcp_catalog(McpCatalogInput {
        server_id: config.server_id.clone(),
        display_name: config.display_name.clone(),
        transport: config.transport.clone(),
        enabled: true,
        connection_state: init.state.clone(),
        trust_state: Some("trusted".into()),
        credential_refs: config
            .credential_definitions
            .iter()
            .map(|c| c.credential_ref.clone())
            .collect(),
        tools: descriptors,
        resources: vec![],
    })?;
    ensure!(
        normalized.source.tools.len() == allowed.len(),
        "normalization changed catalog size"
    );
    for tool in &normalized.source.tools {
        ensure!(
            tool.permission_level == ToolPermissionLevel::Read
                && tool.max_result_bytes == Some(65536),
            "unexpected normalized authority or budget"
        );
    }
    let bound = std::env::var("ZEN_MCP_EXTERNAL_RESULT_BOUND")
        .ok()
        .map(|v| v.parse::<usize>())
        .transpose()?
        .unwrap_or(65536);
    ensure!(
        (64..=65536).contains(&bound) && (cases.observation_only || bound == 65536),
        "small bound requires explicit observation mode"
    );
    let repeat = std::env::var("ZEN_MCP_EXTERNAL_REPEAT")
        .ok()
        .map(|v| v.parse::<usize>())
        .transpose()?
        .unwrap_or(0);
    ensure!(
        repeat <= 30 && (!cases.observation_only || repeat == 0),
        "invalid repeat count"
    );
    let executor = McpToolExecutor::new_with_transport_result_bound_and_timeout_maps(
        client.clone(),
        [(config.server_id.clone(), config.transport.clone())].into(),
        [(config.server_id.clone(), bound)].into(),
        [(config.server_id.clone(), config.tool_execution_timeout_secs)].into(),
    );
    let mut evidence = vec![];
    for case in &cases.cases {
        if case.expected_http_status.is_some() {
            continue;
        }
        // Unknown/unregistered tools never enter the executor, which is not itself an authorization registry.
        ensure!(
            allowed.contains(&case.raw_tool_name) && discovered.contains(&case.raw_tool_name),
            "case tool is not admitted"
        );
        let normalized_name = format!("mcp.{}.{}", config.server_id, case.raw_tool_name);
        ensure!(
            normalized
                .source
                .tools
                .iter()
                .any(|t| t.name == normalized_name),
            "missing normalized tool"
        );
        let mut row = sample_case(
            &client,
            &executor,
            &config.server_id,
            case,
            bound,
            cases.observation_only,
        )
        .await?;
        let mut warm = vec![];
        for _ in 0..repeat {
            let sample =
                sample_case(&client, &executor, &config.server_id, case, bound, false).await?;
            warm.push(json!({"client_ms":sample["client_ms"],"executor_ms":sample["executor_ms"],
                "client_bytes":sample["client_returned_bytes"],"executor_bytes":sample["executor_bytes"]}));
        }
        row["warm_samples"] = json!(warm);
        if !cases.observation_only {
            let request = McpInvokeToolRequest {
                server_id: config.server_id.clone(),
                raw_tool_name: case.raw_tool_name.clone(),
                input_json: case.arguments.to_string(),
                max_result_bytes: bound,
            };
            let timed = || async {
                let started = Instant::now();
                let result = client.invoke_tool(request.clone()).await?;
                ensure!(
                    !result.truncated && result.is_error == case.expected_error_code.is_some(),
                    "concurrent call status mismatch"
                );
                Ok::<_, anyhow::Error>((
                    started.elapsed().as_secs_f64() * 1000.0,
                    result.returned_bytes,
                ))
            };
            let started = Instant::now();
            let (a, b) = tokio::join!(timed(), timed());
            let (a, b) = (a?, b?);
            row["concurrent_two"] = json!({"elapsed_ms":started.elapsed().as_secs_f64()*1000.0,"individual_ms":[a.0,b.0],"returned_bytes":[a.1,b.1]});
        }

        evidence.push(row);
    }
    // A write-capable context is rejected even for a listed read-only HTTP tool.
    let first = cases
        .cases
        .iter()
        .find(|c| c.expected_http_status.is_none())
        .ok_or_else(|| anyhow::anyhow!("no tool case"))?;
    let mut context = ToolExecutionContext::test_default();
    context.sandbox_profile = SandboxProfile::filesystem_write();
    ensure!(
        executor
            .execute_tool(ToolExecutionRequest {
                max_result_bytes: None,
                tool_name: format!("mcp.{}.{}", config.server_id, first.raw_tool_name),
                input_json: first.arguments.to_string(),
                context,
                backend: Some(ToolBackend::Mcp),
            })
            .await
            .is_err(),
        "HTTP mutation context accepted"
    );
    let output = json!({"requested_protocol_version":cases.protocol_version,"initialize_state":init.state,"initialize_message":init.message,"observation_only":cases.observation_only,"result_bound":bound,"sample_order":"executor_then_client",
        "missing_credential_rejected":true,"unauthorized_http_rejected":true,"http_write_context_rejected":true,
        "normalized_tools":normalized.source.tools.iter().map(|t|t.name.clone()).collect::<Vec<_>>(),"cases":evidence});
    if let Ok(path) = std::env::var("ZEN_MCP_EXTERNAL_OUTPUT") {
        fs::write(path, serde_json::to_vec_pretty(&output)?)?;
        println!("external contract evidence written");
    } else {
        println!("MCP_EXTERNAL_EVIDENCE={output}");
    }
    client.close(&config.server_id).await?;
    Ok(())
}

#[test]
fn observation_mode_is_explicit_external_data() -> Result<()> {
    let normal = parse_cases(
        r#"{"protocol_version":"2025-06-18","cases":[{"case_id":"x","raw_tool_name":"echo","arguments":{},"expected_payload":{}}]}"#,
    )?;
    assert!(!normal.observation_only);
    let observation = parse_cases(
        r#"{"protocol_version":"2025-06-18","observation_only":true,"cases":[{"case_id":"x","raw_tool_name":"echo","arguments":{},"expected_payload":{}}]}"#,
    )?;
    assert!(observation.observation_only);
    Ok(())
}
