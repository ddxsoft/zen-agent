use zen_agent_client::snapshots::{RuntimeToolCompletionSnapshot, ToolCallSnapshot};

use crate::{
    block_id_from_parts, bound_tool_result_text, redact_operator_text,
    semantic_digest_of_redacted_fields, BlockMeta, CollapsePosture, PresentationBlock,
    PresentationDocument, ProjectionSession, ProjectionWarning, Sensitivity, ToolCallBlock,
    ToolResultBlock, PRESENTATION_SCHEMA_VERSION,
};

pub fn project_tool_call(
    snapshot: &ToolCallSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let (tool_name, restricted) = safe_tool_name(&snapshot.tool_name);
    let summary = format!("{} {}", tool_name, snapshot.lifecycle_state);
    project_tool_call_fields(snapshot, tool_name, summary, restricted, session)
}

pub fn project_tool_event(
    event_type: &str,
    value: &serde_json::Value,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let state = match event_type {
        "ToolCallRequested" => "REQUESTED",
        "ToolCallStarted" => "STARTED",
        "ToolCallCompleted" => "COMPLETED",
        "ToolCallFailed" => "FAILED",
        other => other,
    };
    let snapshot = ToolCallSnapshot {
        tool_call_id: json_str(value, "tool_call_id").to_owned(),
        task_id: json_str(value, "task_id").to_owned(),
        tool_name: json_str(value, "tool_name").to_owned(),
        lifecycle_state: state.to_owned(),
        output_json: String::new(),
    };
    let (tool_name, name_restricted) = safe_tool_name(&snapshot.tool_name);
    let (outcome, outcome_restricted) = value
        .get("outcome")
        .and_then(serde_json::Value::as_str)
        .map(redact_operator_text)
        .unwrap_or_default();
    let summary = if outcome.is_empty() {
        tool_name.clone()
    } else {
        format!("{tool_name} {outcome}")
    };
    project_tool_call_fields(
        &snapshot,
        tool_name,
        summary,
        name_restricted || outcome_restricted,
        session,
    )
}

fn project_tool_call_fields(
    snapshot: &ToolCallSnapshot,
    tool_name: String,
    summary: String,
    restricted: bool,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let identity = if snapshot.tool_call_id.trim().is_empty() {
        snapshot.task_id.as_str()
    } else {
        snapshot.tool_call_id.as_str()
    };
    let block_id = block_id_from_parts(&["tool-call", identity]);
    let digest = semantic_digest_of_redacted_fields(&[
        tool_name.as_str(),
        snapshot.lifecycle_state.as_str(),
        summary.as_str(),
    ]);
    let update = session.observe_snapshot_block(&block_id, &digest);
    let block = ToolCallBlock {
        meta: BlockMeta {
            id: update.block_id,
            revision: update.revision,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: if restricted {
                Sensitivity::RestrictedOmitted
            } else {
                Sensitivity::OperatorSafe
            },
            collapse: CollapsePosture::Expanded,
        },
        tool_name,
        state: snapshot.lifecycle_state.clone(),
        summary,
    };
    document(
        PresentationBlock::ToolCall(block),
        restricted.then_some(ProjectionWarning::RestrictedOmitted {
            block_kind: "tool_call",
        }),
    )
}

pub fn project_tool_result_shadow(
    snapshot: &ToolCallSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let identity = if snapshot.tool_call_id.trim().is_empty() {
        snapshot.task_id.as_str()
    } else {
        snapshot.tool_call_id.as_str()
    };
    project_tool_result_fields(identity, &snapshot.output_json, session)
}

pub fn project_runtime_tool_completion(
    snapshot: &RuntimeToolCompletionSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let identity = if snapshot.tool_call_id.trim().is_empty() {
        snapshot.task_id.as_str()
    } else {
        snapshot.tool_call_id.as_str()
    };
    project_tool_result_fields(identity, &snapshot.output_text, session)
}

fn project_tool_result_fields(
    identity: &str,
    output_text: &str,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let original_bytes = output_text.len();
    let (redacted, restricted) = redact_operator_text(output_text);
    let (text, truncated, _) = bound_tool_result_text(&redacted);
    let block_id = block_id_from_parts(&["tool-result-shadow", identity]);
    let digest = semantic_digest_of_redacted_fields(&[
        text.as_str(),
        if truncated { "truncated" } else { "complete" },
        &original_bytes.to_string(),
    ]);
    let update = session.observe_snapshot_block(&block_id, &digest);
    let block = ToolResultBlock {
        meta: BlockMeta {
            id: update.block_id,
            revision: update.revision,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: if restricted {
                Sensitivity::RestrictedOmitted
            } else {
                Sensitivity::OperatorSafe
            },
            collapse: CollapsePosture::Collapsed,
        },
        text,
        truncated,
        original_bytes,
    };
    let warning = if restricted {
        Some(ProjectionWarning::RestrictedOmitted {
            block_kind: "tool_result",
        })
    } else if truncated {
        Some(ProjectionWarning::Truncated {
            block_kind: "tool_result",
            original_bytes,
        })
    } else {
        None
    };
    document(PresentationBlock::ToolResult(block), warning)
}

fn safe_tool_name(value: &str) -> (String, bool) {
    let (redacted, restricted) = redact_operator_text(value);
    if restricted {
        return (redacted, true);
    }
    let allowlisted = !value.trim().is_empty()
        && value.len() <= 128
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | ':' | '/')
        });
    if allowlisted {
        (value.to_owned(), false)
    } else {
        ("REDACTED".to_owned(), true)
    }
}

fn json_str<'a>(value: &'a serde_json::Value, key: &str) -> &'a str {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
}

fn document(block: PresentationBlock, warning: Option<ProjectionWarning>) -> PresentationDocument {
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![block],
        warnings: warning.into_iter().collect(),
    }
}
