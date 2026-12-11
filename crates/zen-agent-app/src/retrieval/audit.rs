//! Retrieval metadata only; source bodies and credential material are excluded.
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(crate) fn is_retrieval(name: &str) -> bool {
    matches!(
        name,
        "native.web.search"
            | "native.web.fetch"
            | "knowledge.search"
            | "knowledge.fetch"
            | "knowledge.feedback"
            | "knowledge.usage_report"
            | "native.history.search"
            | "native.history.read"
    )
}
#[derive(Serialize)]
pub(crate) struct RetrievalAuditEvidence {
    provider: String,
    input_digest: String,
    dispatched: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    budget_charged_credits: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_budget_units: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_requests: Option<u64>,
    provider_reported_credits: Option<u32>,
    provider_request_id: Option<String>,
    returned_bytes: usize,
    truncated: bool,
    reason_code: Option<String>,
    state: Option<String>,
    elapsed_millis: u64,
    backends: Vec<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    query_results: Vec<Value>,
}
pub(crate) fn event_payload(
    tool: &zen_agent_domain::ToolCallRecord,
    payload: String,
    output: Option<&str>,
) -> anyhow::Result<String> {
    if !is_retrieval(&tool.tool_name) {
        return Ok(payload);
    }
    let input = super::contract::parse_retrieval_input(&tool.tool_name, &tool.input_json);
    let digest_bytes = input
        .and_then(|input| {
            use super::contract::RetrievalToolInput;
            let input = match input {
                RetrievalToolInput::WebSearch(i) => RetrievalToolInput::WebSearch(i.normalized()?),
                RetrievalToolInput::WebFetch(zen_agent_domain::WebFetchInput::Initial {
                    mut extract,
                    max_output_bytes,
                }) => {
                    extract.urls = extract
                        .urls
                        .iter()
                        .map(|u| zen_agent_adapters::normalize_web_url(u))
                        .collect::<Result<_, _>>()?;
                    RetrievalToolInput::WebFetch(zen_agent_domain::WebFetchInput::Initial {
                        extract,
                        max_output_bytes,
                    })
                }
                i => i,
            };
            serde_json::to_vec(&input).map_err(|_| zen_agent_domain::invalid_argument())
        })
        .unwrap_or_else(|_| tool.input_json.as_bytes().to_vec());
    let value: Value = output
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null);
    let web = tool.tool_name.starts_with("native.web.");
    let brave = tool.tool_name == "native.web.search" && value["provider"] == "brave";
    let charged = value["usage"]["budget_charged_credits"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    let knowledge = matches!(
        tool.tool_name.as_str(),
        "knowledge.search" | "knowledge.fetch"
    );
    // Only trusted execution results supply provenance. Model arguments never do.
    let mut backends = value["diagnostics"]["backend_diagnostics"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if knowledge {
        if let Some(failure) = value.get("knowledge_backend").filter(|v| v.is_object()) {
            backends.push(failure.clone());
        } else if tool.tool_name == "knowledge.fetch"
            && value["citation"]["reference"]["backend_id"].is_string()
        {
            backends.push(json!({"backend_id":value["citation"]["reference"]["backend_id"],"adapter_kind":value["adapter_kind"].as_str().unwrap_or("knowledge"),"backend_request_id":if value["adapter_kind"] == "zenkb_http" {value["metadata"]["backend_request_id"].clone()} else {Value::Null}}));
        }
    }
    let kinds = backends
        .iter()
        .filter_map(|v| v["adapter_kind"].as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let knowledge_provider = if kinds.len() == 1 {
        kinds.iter().next().copied().unwrap_or("knowledge")
    } else if kinds.is_empty() {
        "knowledge"
    } else {
        "mixed"
    };
    let request_id = if knowledge && backends.len() == 1 {
        backends[0]["backend_request_id"].as_str()
    } else {
        value["provider_request_id"].as_str()
    };
    let evidence = RetrievalAuditEvidence {
        provider: if brave {
            "brave"
        } else if web {
            "tavily"
        } else if matches!(
            tool.tool_name.as_str(),
            "knowledge.feedback" | "knowledge.usage_report"
        ) {
            "local_feedback"
        } else if tool.tool_name.starts_with("native.history.") {
            "local_history"
        } else {
            knowledge_provider
        }
        .into(),
        input_digest: format!("{:x}", Sha256::digest(&digest_bytes)),
        dispatched: value["dispatched"].as_bool().unwrap_or(web && charged > 0)
            || (knowledge
                && backends
                    .iter()
                    .any(|b| b["backend_request_id"].as_str().is_some())),
        budget_charged_credits: (!brave).then_some(charged),
        local_budget_units: value["usage"]["local_budget_units"].as_u64(),
        provider_requests: value["usage"]["provider_requests"].as_u64(),
        provider_reported_credits: value["usage"]["provider_reported_credits"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok()),
        provider_request_id: if knowledge {
            request_id
                .filter(|s| zen_agent_domain::KnowledgeBackendFailure::allowed_request_id(s))
                .map(str::to_owned)
        } else {
            request_id.map(|s| {
                let mut end = s.len().min(128);
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                s[..end].to_owned()
            })
        },
        state: value["state"].as_str().map(str::to_owned),
        elapsed_millis: u64::try_from(
            (tool.updated_at - tool.created_at)
                .whole_milliseconds()
                .max(0),
        )
        .unwrap_or(u64::MAX),
        backends: if knowledge { backends } else { Vec::new() },
        query_results: if tool.tool_name == "native.web.search" {
            value["query_results"]
                .as_array()
                .into_iter()
                .flatten()
                .take(5)
                .enumerate()
                .map(|(index, query)| {
                    let mut evidence = json!({
                        "index": index,
                        "state": query["state"],
                        "reason_code": query["reason_code"],
                        "budget_charged_credits": query["budget_charged_credits"],
                        "provider_reported_credits": query["provider_reported_credits"],
                        "provider_request_id": query["provider_request_id"],
                    });
                    if brave {
                        let fields = evidence.as_object_mut().expect("query evidence");
                        fields.remove("budget_charged_credits");
                        fields.remove("provider_reported_credits");
                        fields.insert("local_budget_units".into(), query["local_budget_units"].clone());
                        fields.insert("provider_requests".into(), query["provider_requests"].clone());
                        fields.insert("provider_reported_usage".into(), Value::Null);
                    }
                    evidence
                })
                .collect()
        } else {
            Vec::new()
        },
        returned_bytes: output.map_or(0, str::len),
        truncated: value["truncated"].as_bool().unwrap_or(false)
            || value["content_truncated"].as_bool().unwrap_or(false),
        reason_code: value["reason_code"].as_str().map(str::to_owned),
    };
    let mut payload: Value = serde_json::from_str(&payload)?;
    if knowledge {
        // Runtime receipts retain metadata, not the model's question or evidence body.
        if let Some(fields) = payload.as_object_mut() {
            let has_output = fields.contains_key("output_json");
            for key in [
                "input_json",
                "input_projection_json",
                "output_json",
                "output_projection_json",
            ] {
                fields.remove(key);
            }
            if has_output {
                fields.insert("output_json".into(), json!(json!({"state":value["state"],"reason_code":value["reason_code"],"redacted":true,"returned_bytes":output.map_or(0,str::len)}).to_string()));
                fields.insert("output_projection_json".into(), Value::Null);
            }
        }
    }
    payload["retrieval_evidence"] = serde_json::to_value(evidence)?;
    Ok(payload.to_string())
}
pub(crate) fn audit_failure(output: Option<&str>) -> String {
    let value: Value = output
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null);
    json!({"state":"failed","reason_code":"retrieval.audit_unavailable","dispatched":value["dispatched"].as_bool().unwrap_or(value["usage"]["budget_charged_credits"].as_u64().unwrap_or(0)>0),"usage":value.get("usage").cloned().unwrap_or_else(||json!({"budget_charged_credits":0,"provider_reported_credits":null,"accounting":"conservative"}))}).to_string()
}
