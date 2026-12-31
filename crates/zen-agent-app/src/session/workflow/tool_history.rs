use std::collections::HashMap;

use anyhow::Result;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zen_agent_domain::{
    ModelCallCompletedPayload, ModelMessage, ModelToolCall, RuntimeEventKind, RuntimeEventRecord,
    ToolCallCompletedPayload, ToolCallId, ToolCallRequestedPayload,
};
use zen_agent_ports::ToolCallStorePort;

pub(crate) fn valid_tool_call_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}

pub(crate) fn tool_input_digest(id: &str, name: &str, arguments: &str) -> String {
    let mut hash = Sha256::new();
    for field in [id, name, arguments] {
        hash.update((field.len() as u64).to_be_bytes());
        hash.update(field.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

fn matches_request(call: &ToolCallRequestedPayload, result: &ToolCallCompletedPayload) -> bool {
    result.task_id == call.task_id
        && result.turn_id == call.turn_id
        && result.tool_name == call.tool_name
}

/// Compaction is keyed by local record ID, whereas the model sees opaque IDs.
/// Omit ambiguous IDs instead of guessing a correspondence from message order.
pub(crate) fn tool_result_bindings(events: &[RuntimeEventRecord]) -> HashMap<String, String> {
    let mut requests = HashMap::new();
    let mut bindings = HashMap::new();
    let mut counts = HashMap::new();
    for event in events {
        match event.event_kind {
            RuntimeEventKind::ToolCallRequested => {
                if let Ok(call) =
                    serde_json::from_str::<ToolCallRequestedPayload>(&event.payload_json)
                {
                    requests.insert(call.tool_call_id.clone(), (&event.session_id, call));
                }
            }
            RuntimeEventKind::ToolCallCompleted | RuntimeEventKind::ToolCallFailed => {
                let Ok(result) =
                    serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json)
                else {
                    continue;
                };
                let provider_id = match requests.remove(&result.tool_call_id) {
                    Some((session_id, call))
                        if *session_id == event.session_id && matches_request(&call, &result) =>
                    {
                        call.provider_tool_call_id.unwrap_or(call.tool_call_id)
                    }
                    Some(_) => continue,
                    // Legacy snapshots sometimes contain only completed tool events.
                    None => result.tool_call_id.clone(),
                };
                *counts.entry(provider_id.clone()).or_insert(0) += 1;
                bindings.insert(result.tool_call_id, provider_id);
            }
            _ => {}
        }
    }
    bindings.retain(|_, provider_id| counts.get(provider_id) == Some(&1));
    bindings
}

/// Only complete exchanges belong in the provider transcript. Keep arguments in
/// memory, separate from the journal (which is also streamed to clients).
#[derive(Default)]
pub(crate) struct ToolHistory {
    batches: HashMap<i64, Vec<(ModelToolCall, ModelMessage)>>,
}

impl ToolHistory {
    pub(crate) async fn load(
        events: &[RuntimeEventRecord],
        store: &dyn ToolCallStorePort,
    ) -> Result<Self> {
        let mut history = Self::default();
        let mut requested = HashMap::new();
        let mut model_call = None;
        let mut batch_start = None;
        for event in events {
            match event.event_kind {
                RuntimeEventKind::ModelCallCompleted => {
                    model_call =
                        serde_json::from_str::<ModelCallCompletedPayload>(&event.payload_json)
                            .ok()
                            .filter(|completion| completion.outcome == "TOOL_CALLS");
                    requested.clear();
                    batch_start = None;
                }
                RuntimeEventKind::UserPromptSubmitted
                | RuntimeEventKind::AssistantTurnCompleted
                | RuntimeEventKind::AssistantTurnFailed
                | RuntimeEventKind::AssistantTurnInterrupted
                | RuntimeEventKind::TurnCancelled
                | RuntimeEventKind::ModelCallStarted => {
                    model_call = None;
                    requested.clear();
                    batch_start = None;
                }
                RuntimeEventKind::ToolCallRequested => {
                    let Ok(call) =
                        serde_json::from_str::<ToolCallRequestedPayload>(&event.payload_json)
                    else {
                        continue;
                    };
                    // Standalone operator commands can also have a generated call ID.
                    if model_call
                        .as_ref()
                        .is_some_and(|model| model.task_id == call.task_id)
                    {
                        requested.insert(call.tool_call_id.clone(), call);
                    }
                }
                RuntimeEventKind::ToolCallCompleted | RuntimeEventKind::ToolCallFailed => {
                    let Ok(result) =
                        serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json)
                    else {
                        continue;
                    };
                    let Some(call) = requested.remove(&result.tool_call_id) else {
                        continue;
                    };
                    if !matches_request(&call, &result) {
                        continue;
                    }
                    let Ok(local_id) = Uuid::parse_str(&call.tool_call_id) else {
                        continue;
                    };
                    let Some(record) = store.get_tool_call(&ToolCallId(local_id)).await? else {
                        continue;
                    };
                    if record.session_id != event.session_id
                        || record.task_id.0.to_string() != call.task_id
                        || record.tool_name != call.tool_name
                    {
                        continue;
                    }
                    let id = call.provider_tool_call_id.unwrap_or(call.tool_call_id);
                    let batch = history
                        .batches
                        .entry(*batch_start.get_or_insert(event.sequence_no))
                        .or_default();
                    if !valid_tool_call_id(&id)
                        || batch.iter().any(|(prior, _)| prior.tool_call_id == id)
                    {
                        continue;
                    }
                    // Stored execution input may have been rewritten locally. Only
                    // replay it when it matches the original model-issued call.
                    let digest = tool_input_digest(&id, &call.tool_name, &record.input_json);
                    let arguments_json = if model_call
                        .as_ref()
                        .is_some_and(|model| model.tool_input_digests.contains(&digest))
                        && matches!(
                            serde_json::from_str(&record.input_json),
                            Ok(serde_json::Value::Object(_))
                        ) {
                        record.input_json
                    } else {
                        "{}".to_owned()
                    };
                    batch.push((
                        ModelToolCall {
                            tool_call_id: id.clone(),
                            tool_name: call.tool_name.clone(),
                            arguments_json,
                        },
                        ModelMessage::tool(id, Some(call.tool_name), result.output_json),
                    ));
                }
                _ => {}
            }
        }
        Ok(history)
    }

    pub(crate) fn append_batch(&mut self, sequence_no: i64, messages: &mut Vec<ModelMessage>) {
        if let Some(batch) = self.batches.remove(&sequence_no).filter(|b| !b.is_empty()) {
            let (calls, results): (Vec<_>, Vec<_>) = batch.into_iter().unzip();
            messages.push(ModelMessage::assistant_tool_calls(calls));
            messages.extend(results);
        }
    }
}
