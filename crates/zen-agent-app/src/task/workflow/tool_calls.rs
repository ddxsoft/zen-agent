use serde_json::json;
use zen_agent_domain::{
    RuntimeEventKind, RuntimeEventRecord, ToolCallCompletedPayload, ToolCallRecord,
    ToolRuntimeContractKind,
};
use zen_agent_ports::{ToolExecutionResult, ToolExecutionStatus};

use crate::task::snapshot::ToolCallSnapshot;

pub(crate) const TOOL_EVENT_OUTPUT_PROJECTION_MAX_BYTES: usize = 16 * 1024;

pub(crate) fn tool_event_output_projection(output_json: &str) -> String {
    zen_agent_adapters::bounded_sanitized_tool_output_projection(
        output_json,
        TOOL_EVENT_OUTPUT_PROJECTION_MAX_BYTES,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedToolPrompt {
    pub(crate) requested_tool_name: String,
    pub(crate) input_json: String,
    pub(crate) provider_tool_call_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LatestToolOutcomeProjection {
    pub(crate) tool_call_id: String,
    pub(crate) tool_name: String,
    pub(crate) outcome: String,
    pub(crate) contract_kind: Option<String>,
    pub(crate) output_json: String,
    pub(crate) not_executed: Option<bool>,
    pub(crate) message: Option<String>,
}

pub(crate) fn build_tool_call_snapshot(tool_call: ToolCallRecord) -> ToolCallSnapshot {
    let output_json = if tool_call.tool_name == "memory.recall_on_demand"
        && tool_call.lifecycle_state == zen_agent_domain::ToolCallLifecycleState::Succeeded
    {
        tool_call.output_json.as_deref().and_then(recall_metadata)
    } else {
        tool_call.output_json
    };
    ToolCallSnapshot {
        tool_call_id: tool_call.tool_call_id.0.to_string(),
        task_id: tool_call.task_id.0.to_string(),
        tool_name: tool_call.tool_name,
        lifecycle_state: tool_call.lifecycle_state.as_str().to_owned(),
        output_json,
    }
}

// Only the model receives excerpts. Keep the task view useful for tracing citations.
fn recall_metadata(output: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(output).ok()?;
    let state = value["state"].as_str()?;
    let reason = value["reason"].as_str()?;
    if !matches!(
        (state, reason),
        ("ok", "matched")
            | ("skipped", "no_match" | "budget_exhausted")
            | ("degraded", "team.retrieval.denied" | "validation_failed"
                | "service_unavailable" | "serialization_failed")
    ) {
        return None;
    }
    let citations = value["citations"]
        .as_array()?
        .iter()
        .map(|citation| {
            let id = uuid::Uuid::parse_str(citation["memory_id"].as_str()?).ok()?;
            Some(json!({"memory_id": id.to_string()}))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(json!({
        "state": state,
        "reason": reason,
        "selected_count": citations.len(),
        "citations": citations,
    }).to_string())
}

pub(crate) fn parse_tool_prompt(prompt_text: &str) -> Option<ParsedToolPrompt> {
    let rest = prompt_text.strip_prefix("tool:")?.trim();
    let (tool_name, raw_input) = rest.split_once(' ').unwrap_or((rest, ""));
    let tool_name = tool_name.trim();
    if tool_name.is_empty() {
        return None;
    }
    let input = raw_input.trim();

    let input_json = match tool_name {
        "legacy.echo" => {
            if input.is_empty() {
                return None;
            }
            if input.starts_with('{') {
                input.to_owned()
            } else {
                json!({ "text": input }).to_string()
            }
        }
        _ => {
            if input.is_empty() {
                "{}".to_owned()
            } else if input.starts_with('{') {
                input.to_owned()
            } else {
                return None;
            }
        }
    };

    Some(ParsedToolPrompt {
        requested_tool_name: tool_name.to_owned(),
        input_json,
        provider_tool_call_id: None,
    })
}

pub(crate) fn tool_runtime_contract_output_json(
    contract_kind: ToolRuntimeContractKind,
    error: impl Into<String>,
    message: impl Into<String>,
    reason: impl Into<String>,
    not_executed: bool,
) -> String {
    json!({
        "contract_kind": contract_kind.as_str(),
        "error": error.into(),
        "message": message.into(),
        "reason": reason.into(),
        "not_executed": not_executed,
        "tool_visible": true,
        "transcript_visible": true,
        "assistant_visible": true,
    })
    .to_string()
}

fn tool_failure_message(error: &str) -> &'static str {
    match error {
        "web.advanced_disabled" => {
            "Advanced web search/extraction is disabled. Use basic or omit the depth parameter."
        }
        _ => "tool execution failed",
    }
}

pub(crate) fn tool_failed_output_json(error: impl Into<String>) -> String {
    let error = error.into();
    tool_runtime_contract_output_json(
        ToolRuntimeContractKind::ToolFailed,
        error.clone(),
        tool_failure_message(&error),
        error.clone(),
        false,
    )
}

pub(crate) fn tool_failed_output_json_with_evidence(
    error: impl Into<String>,
    evidence_json: &str,
) -> String {
    let error = error.into();
    let mut value = match serde_json::from_str::<serde_json::Value>(evidence_json) {
        Ok(serde_json::Value::Object(map)) => serde_json::Value::Object(map),
        _ => json!({ "raw_output_json": evidence_json }),
    };
    let object = value.as_object_mut().expect("tool failure evidence object");
    object.insert(
        "contract_kind".to_owned(),
        json!(ToolRuntimeContractKind::ToolFailed.as_str()),
    );
    object.insert("error".to_owned(), json!(error.clone()));
    object.insert("message".to_owned(), json!(tool_failure_message(&error)));
    object.insert("reason".to_owned(), json!(error));
    object.insert("not_executed".to_owned(), json!(false));
    object.insert("tool_visible".to_owned(), json!(true));
    object.insert("transcript_visible".to_owned(), json!(true));
    object.insert("assistant_visible".to_owned(), json!(true));
    value.to_string()
}

pub(crate) fn tool_execution_failure_message(
    tool_name: &str,
    execution: &ToolExecutionResult,
) -> Option<String> {
    if let ToolExecutionStatus::Failed { message } = &execution.status {
        return Some(message.clone());
    }

    if tool_name == "native.shell.run" {
        return serde_json::from_str::<serde_json::Value>(&execution.output_json)
            .ok()
            .and_then(|value| {
                value
                    .get("timed_out")
                    .and_then(|item| item.as_bool())
                    .filter(|timed_out| *timed_out)
                    .map(|_| {
                        let timeout_secs = value.get("timeout_secs").and_then(|item| item.as_u64());
                        let elapsed_ms = value.get("elapsed_ms").and_then(|item| item.as_u64());
                        match (timeout_secs, elapsed_ms) {
                            (Some(timeout_secs), Some(elapsed_ms)) => format!(
                                "shell command timed out after {timeout_secs}s ({elapsed_ms} ms elapsed)"
                            ),
                            (Some(timeout_secs), None) => {
                                format!("shell command timed out after {timeout_secs}s")
                            }
                            _ => "shell command timed out".to_owned(),
                        }
                    })
            });
    }

    None
}

fn local_executable_latest_message(value: &serde_json::Value) -> Option<String> {
    if value.get("contract_kind").and_then(|item| item.as_str())
        != Some("local_executable_tool_output")
    {
        return None;
    }

    let source_kind = value
        .get("source_kind")
        .and_then(|item| item.as_str())
        .unwrap_or_default();
    let source_id = value
        .get("source_id")
        .and_then(|item| item.as_str())
        .unwrap_or_default();
    let reason_code = value
        .get("reason_code")
        .and_then(|item| item.as_str())
        .unwrap_or_default();
    let exit_status = value
        .get("exit_status")
        .and_then(|item| item.as_i64())
        .unwrap_or_default();
    let original_bytes = value
        .get("original_bytes")
        .and_then(|item| item.as_u64())
        .unwrap_or_default();
    let returned_bytes = value
        .get("returned_bytes")
        .and_then(|item| item.as_u64())
        .unwrap_or_default();
    let truncated = value
        .get("truncated")
        .and_then(|item| item.as_bool())
        .unwrap_or_default();
    let redaction_marker = value
        .get("redaction_marker")
        .and_then(|item| item.as_str())
        .unwrap_or_default();
    let recovery_hint = value
        .get("recovery_hint")
        .and_then(|item| item.as_str())
        .unwrap_or_default();

    Some(format!(
        "local_executable source={source_kind}/{source_id} reason={reason_code} exit={exit_status} bytes={original_bytes}/{returned_bytes} truncated={truncated} redaction={redaction_marker} recovery={recovery_hint}"
    ))
}

pub(crate) fn latest_tool_outcome_projection(
    events: &[RuntimeEventRecord],
) -> Option<LatestToolOutcomeProjection> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ToolCallCompleted)
        .and_then(|event| {
            serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json).ok()
        })
        .map(|payload| {
            let output = serde_json::from_str::<serde_json::Value>(&payload.output_json).ok();
            LatestToolOutcomeProjection {
                tool_call_id: payload.tool_call_id,
                tool_name: payload.tool_name,
                outcome: payload.outcome,
                output_json: payload.output_json,
                contract_kind: output
                    .as_ref()
                    .and_then(|value| value.get("contract_kind"))
                    .and_then(|value| value.as_str())
                    .map(ToOwned::to_owned),
                not_executed: output
                    .as_ref()
                    .and_then(|value| value.get("not_executed"))
                    .and_then(|value| value.as_bool()),
                message: output
                    .as_ref()
                    .and_then(local_executable_latest_message)
                    .or_else(|| {
                        output
                            .as_ref()
                            .and_then(|value| value.get("message").or_else(|| value.get("error")))
                            .and_then(|value| value.as_str())
                            .map(ToOwned::to_owned)
                    }),
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{tool_event_output_projection, TOOL_EVENT_OUTPUT_PROJECTION_MAX_BYTES};

    #[test]
    fn recall_privacy_preserves_degraded_reasons_without_content() {
        for reason in [
            "team.retrieval.denied",
            "validation_failed",
            "service_unavailable",
            "serialization_failed",
        ] {
            let value = serde_json::json!({"state":"degraded","reason":reason,
                "citations":[],"summary":"private"});
            let output = super::recall_metadata(&value.to_string()).expect("degraded metadata");
            assert!(!output.contains("private"));
            let parsed: serde_json::Value = serde_json::from_str(&output).unwrap();
            assert_eq!(parsed["reason"], reason);
            assert_eq!(parsed["selected_count"], 0);
        }
    }

    #[test]
    fn tool_event_output_projection_uses_fixed_budget() -> anyhow::Result<()> {
        let raw = serde_json::json!({ "stdout": "界".repeat(20_000) }).to_string();
        let projection = tool_event_output_projection(&raw);

        assert_eq!(TOOL_EVENT_OUTPUT_PROJECTION_MAX_BYTES, 16 * 1024);
        assert!(projection.len() <= TOOL_EVENT_OUTPUT_PROJECTION_MAX_BYTES);
        assert!(!projection.is_empty());
        serde_json::from_str::<serde_json::Value>(&projection)?;
        Ok(())
    }
}

#[cfg(test)]
mod web_depth_failure_tests {
    #[test]
    fn advanced_disabled_has_actionable_message_in_both_failure_paths() {
        for output in [
            super::tool_failed_output_json("web.advanced_disabled"),
            super::tool_failed_output_json_with_evidence(
                "web.advanced_disabled",
                r#"{"dispatched":false}"#,
            ),
        ] {
            let value: serde_json::Value = serde_json::from_str(&output).unwrap();
            assert_eq!(value["reason"], "web.advanced_disabled");
            assert!(value["message"].as_str().unwrap().contains("Use basic"));
        }
    }
}
