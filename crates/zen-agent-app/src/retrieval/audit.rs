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
    budget_charged_credits: u32,
    provider_reported_credits: Option<u32>,
    provider_request_id: Option<String>,
    returned_bytes: usize,
    truncated: bool,
    reason_code: Option<String>,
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
    let charged = value["usage"]["budget_charged_credits"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    let evidence = RetrievalAuditEvidence {
        provider: if web {
            "tavily"
        } else if matches!(
            tool.tool_name.as_str(),
            "knowledge.feedback" | "knowledge.usage_report"
        ) {
            "local_feedback"
        } else if tool.tool_name.starts_with("native.history.") {
            "local_history"
        } else {
            "filesystem"
        }
        .into(),
        input_digest: format!("{:x}", Sha256::digest(&digest_bytes)),
        dispatched: value["dispatched"].as_bool().unwrap_or(web && charged > 0),
        budget_charged_credits: charged,
        provider_reported_credits: value["usage"]["provider_reported_credits"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok()),
        provider_request_id: value["provider_request_id"].as_str().map(|s| {
            let mut n = s.len().min(128);
            while !s.is_char_boundary(n) {
                n -= 1;
            }
            s[..n].to_owned()
        }),
        returned_bytes: output.map_or(0, str::len),
        truncated: value["truncated"].as_bool().unwrap_or(false)
            || value["content_truncated"].as_bool().unwrap_or(false),
        reason_code: value["reason_code"].as_str().map(str::to_owned),
    };
    let mut payload: Value = serde_json::from_str(&payload)?;
    payload["retrieval_evidence"] = serde_json::to_value(evidence)?;
    Ok(payload.to_string())
}
pub(crate) fn audit_failure(output: Option<&str>) -> String {
    let value: Value = output
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null);
    json!({"state":"failed","reason_code":"retrieval.audit_unavailable","dispatched":value["dispatched"].as_bool().unwrap_or(value["usage"]["budget_charged_credits"].as_u64().unwrap_or(0)>0),"usage":value.get("usage").cloned().unwrap_or_else(||json!({"budget_charged_credits":0,"provider_reported_credits":null,"accounting":"conservative"}))}).to_string()
}
