use zen_agent_client::snapshots::ApprovalRequestSnapshot;

use crate::{
    block_id_from_parts, redact_operator_text, semantic_digest_of_redacted_fields, ApprovalBlock,
    BlockMeta, CollapsePosture, PresentationBlock, PresentationDocument, ProjectionSession,
    ProjectionWarning, Sensitivity, PRESENTATION_SCHEMA_VERSION,
};

pub fn project_approval(
    snapshot: &ApprovalRequestSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let mut restricted = false;
    let action = safe_action(&snapshot.requested_action, &mut restricted);
    let command = snapshot
        .command
        .as_deref()
        .map(|value| safe_text(value, &mut restricted));
    let path = snapshot.path.as_deref().map(|value| {
        if is_absolute_like(value)
            && !is_beneath(value, snapshot.workspace_root.as_deref())
            && !is_beneath(value, snapshot.authorization_root.as_deref())
        {
            restricted = true;
            "[omitted:absolute_path]".to_owned()
        } else {
            safe_text(value, &mut restricted)
        }
    });
    if !snapshot.remembered_decision_state.trim().is_empty() {
        restricted = true;
    }
    let target = command
        .filter(|value| !value.trim().is_empty())
        .or_else(|| path.filter(|value| !value.trim().is_empty()))
        .unwrap_or_else(|| action.clone());
    let target_kind = if snapshot
        .command
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
    {
        "command"
    } else if snapshot
        .path
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
    {
        "path"
    } else {
        "action"
    };
    let (risk, risk_restricted) = redact_operator_text(&snapshot.risk_reason);
    restricted |= risk_restricted;
    let reason_code = (!risk.trim().is_empty() && !risk_restricted).then(|| risk.clone());

    let mut summary_parts = vec![format!("action={action}"), format!("target={target}")];
    if !snapshot.sandbox_profile_name.trim().is_empty() {
        summary_parts.push(format!("sandbox={}", snapshot.sandbox_profile_name));
    }
    if snapshot.estimated_tool_units > 0 {
        summary_parts.push(format!("tool_units={}", snapshot.estimated_tool_units));
    }
    if !risk.trim().is_empty() {
        summary_parts.push(format!("risk={risk}"));
    }
    let summary = summary_parts.join(" | ");
    let mut fields = vec![
        field("action", action),
        field("target_kind", target_kind),
        field("target", target),
    ];
    if !snapshot.sandbox_profile_name.trim().is_empty() {
        fields.push(field("sandbox", &snapshot.sandbox_profile_name));
    }
    if snapshot.estimated_tool_units > 0 {
        fields.push(field(
            "tool_units",
            snapshot.estimated_tool_units.to_string(),
        ));
    }
    if !risk.trim().is_empty() {
        fields.push(field("risk", risk));
    }
    let request_digest =
        block_id_from_parts(&["approval-request", snapshot.approval_request_id.as_str()]).0;
    let semantic_digest = semantic_digest_of_redacted_fields(&[
        request_digest.as_str(),
        snapshot.approval_state.as_str(),
        summary.as_str(),
        reason_code.as_deref().unwrap_or_default(),
    ]);
    let block_id = block_id_from_parts(&["approval", request_digest.as_str()]);
    let update = session.observe_snapshot_block(&block_id, &semantic_digest);
    let block = ApprovalBlock {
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
        request_digest,
        state: snapshot.approval_state.clone(),
        summary,
        reason_code,
        fields,
    };
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![PresentationBlock::Approval(block)],
        warnings: if restricted {
            vec![ProjectionWarning::RestrictedOmitted {
                block_kind: "approval",
            }]
        } else {
            Vec::new()
        },
    }
}

pub fn project_approval_event(
    value: &serde_json::Value,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let string = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let optional_string = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
    };
    let snapshot = ApprovalRequestSnapshot {
        approval_request_id: string("approval_request_id"),
        task_id: string("task_id"),
        approval_state: value
            .get("approval_state")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("PENDING")
            .to_owned(),
        requested_action: string("requested_action"),
        reason: string("reason"),
        resolution_note: String::new(),
        command: optional_string("command"),
        path: optional_string("path"),
        workspace_root: optional_string("workspace_root"),
        authorization_root: optional_string("authorization_root"),
        working_directory: optional_string("working_directory"),
        sandbox_profile_name: string("sandbox_profile_name"),
        estimated_tool_units: value
            .get("estimated_tool_units")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or_default()
            .min(u32::MAX as u64) as u32,
        risk_reason: string("risk_reason"),
        pattern_key: string("pattern_key"),
        operator_explanation: String::new(),
        remembered_decision_state: String::new(),
        sandbox_approval: None,
    };
    project_approval(&snapshot, session)
}

fn field(key: &'static str, value: impl Into<String>) -> crate::PresentationField {
    crate::PresentationField {
        key,
        value: value.into(),
    }
}

fn safe_action(value: &str, restricted: &mut bool) -> String {
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(value) {
        if let Some(tool_name) = json.get("tool_name").and_then(serde_json::Value::as_str) {
            return safe_text(tool_name, restricted);
        }
        *restricted = true;
        return "[omitted:provider_payload]".to_owned();
    }
    safe_text(value, restricted)
}

fn safe_text(value: &str, restricted: &mut bool) -> String {
    let (safe, omitted) = redact_operator_text(value);
    *restricted |= omitted;
    safe
}

fn is_absolute_like(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.starts_with('/')
        || value.starts_with('\\')
        || (bytes.len() >= 3 && bytes[1] == b':' && matches!(bytes[2], b'/' | b'\\'))
}

fn is_beneath(value: &str, root: Option<&str>) -> bool {
    let normalize = |text: &str| text.replace('\\', "/").to_ascii_lowercase();
    root.filter(|root| !root.trim().is_empty())
        .is_some_and(|root| normalize(value).starts_with(&normalize(root)))
}
