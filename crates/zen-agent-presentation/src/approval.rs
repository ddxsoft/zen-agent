use unicode_width::UnicodeWidthChar;
use zen_agent_client::snapshots::{
    ApprovalRequestSnapshot, ApprovalScopeSnapshot, SandboxApprovalProtocolSnapshot,
};

use crate::{
    block_id_from_parts, redact_operator_text, semantic_digest_of_redacted_fields, ApprovalBlock,
    BlockMeta, CollapsePosture, PresentationBlock, PresentationDocument, ProjectionSession,
    ProjectionWarning, Sensitivity, PRESENTATION_SCHEMA_VERSION,
};

pub fn project_approval(
    snapshot: &ApprovalRequestSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let (mut summary, mut fields, reason_code, mut restricted) =
        if let Some(protocol) = &snapshot.sandbox_approval {
            typed_approval_projection(protocol)
        } else {
            legacy_approval_projection(snapshot)
        };
    if snapshot.requested_action == "native.shell.run" {
        fields.push(field("requested_tool", "native.shell.run"));
        if let Some(command) = snapshot
            .command
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            if command.len() <= 4096
                && command.chars().all(|character| {
                    UnicodeWidthChar::width(character).is_some_and(|width| width > 0)
                })
            {
                let (command, omitted) = redact_operator_text(command);
                restricted |= omitted;
                if !omitted {
                    fields.push(field("command_reviewable", "true"));
                }
                if snapshot.sandbox_approval.is_some() {
                    summary.push_str(" | command=");
                    summary.push_str(&command);
                }
                fields.push(field("command", command));
            } else {
                restricted = true;
                fields.push(field("command", "[omitted:invalid_command]"));
            }
        }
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

fn legacy_approval_projection(
    snapshot: &ApprovalRequestSnapshot,
) -> (String, Vec<crate::PresentationField>, Option<String>, bool) {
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
    (summary, fields, reason_code, restricted)
}

fn typed_approval_projection(
    protocol: &SandboxApprovalProtocolSnapshot,
) -> (String, Vec<crate::PresentationField>, Option<String>, bool) {
    let mut restricted = false;
    let Some(exact) = protocol.execution_summary.as_ref() else {
        restricted = true;
        return (
            "action=restricted/unknown | target=restricted/unknown".to_owned(),
            vec![
                field("action", "restricted/unknown"),
                field("target", "restricted/unknown"),
                field("requested_scope", "restricted/unknown"),
                field("legal_scopes", "restricted/unknown"),
            ],
            None,
            restricted,
        );
    };

    let action = typed_text_or_unknown(&exact.safe_action, &mut restricted);
    let target = typed_target_or_unknown(&exact.target, &mut restricted);
    let workspace = typed_text_or_unknown(&exact.workspace_id, &mut restricted);
    let operation_family = typed_text_or_unknown(&exact.operation_family, &mut restricted);
    let risks = list_or_unknown(&exact.risks, &mut restricted);
    let policy_revision = typed_text_or_unknown(&exact.policy_revision, &mut restricted);
    let expires_at = typed_text_or_unknown(&exact.expires_at, &mut restricted);
    let backend = typed_text_or_unknown(&exact.backend, &mut restricted);
    let attestation = typed_text_or_unknown(&exact.bounded_attestation, &mut restricted);
    let mounts = if exact.mounts.is_empty() {
        restricted = true;
        "restricted/unknown".to_owned()
    } else {
        exact
            .mounts
            .iter()
            .map(|mount| {
                format!(
                    "{} ({})",
                    typed_mount_target(&mount.target, &mut restricted),
                    typed_text_or_unknown(&mount.access, &mut restricted)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let network = typed_text_or_unknown(&exact.network_mode, &mut restricted);
    let environment_policy = exact
        .environment_policy
        .as_ref()
        .map(|policy| {
            format!(
                "{} ({})",
                typed_text_or_unknown(&policy.name, &mut restricted),
                typed_text_or_unknown(&policy.digest, &mut restricted)
            )
        })
        .unwrap_or_else(|| {
            restricted = true;
            "restricted/unknown".to_owned()
        });
    let resource_ceilings = exact
        .resource_ceilings
        .as_ref()
        .map(format_resource_ceilings)
        .unwrap_or_else(|| {
            restricted = true;
            "restricted/unknown".to_owned()
        });
    let requested_scope = scope_label(protocol.requested_scope, &mut restricted);
    let legal_scopes = if protocol.legal_scopes.is_empty()
        || protocol
            .legal_scopes
            .iter()
            .any(|scope| matches!(scope, ApprovalScopeSnapshot::Unknown(_)))
    {
        restricted = true;
        "restricted/unknown".to_owned()
    } else {
        protocol
            .legal_scopes
            .iter()
            .copied()
            .map(|scope| scope_label(scope, &mut restricted))
            .collect::<Vec<_>>()
            .join(",")
    };

    let mut fields = vec![
        field("action", &action),
        field("target", &target),
        field("workspace", workspace),
        field("operation_family", operation_family),
        field("risks", &risks),
        field("policy_revision", policy_revision),
        field("expires_at", expires_at),
        field("backend", backend),
        field("attestation", attestation),
        field(
            "resource_identity_changed",
            exact.resource_identity_changed.to_string(),
        ),
        field("mounts", mounts),
        field("network", network),
        field("environment_policy", environment_policy),
        field("resource_ceilings", resource_ceilings),
        field("requested_scope", requested_scope),
        field("legal_scopes", legal_scopes),
    ];

    let known_scopes = protocol
        .legal_scopes
        .iter()
        .all(|scope| !matches!(scope, ApprovalScopeSnapshot::Unknown(_)));
    if known_scopes {
        if let Some(reusable) = protocol.reusable_scope_summary.as_ref() {
            let reusable_scope = protocol
                .legal_scopes
                .iter()
                .copied()
                .find(|scope| {
                    matches!(
                        scope,
                        ApprovalScopeSnapshot::Session | ApprovalScopeSnapshot::ExactRule
                    )
                })
                .map(|scope| scope_label(scope, &mut restricted))
                .unwrap_or_else(|| {
                    restricted = true;
                    "restricted/unknown".to_owned()
                });
            fields.push(field(
                "reusable_scope",
                format!(
                    "{reusable_scope} envelope: {}",
                    typed_text_or_unknown(&reusable.safe_action, &mut restricted)
                ),
            ));
            fields.push(field(
                "reusable_expires_at",
                typed_text_or_unknown(&reusable.expires_at, &mut restricted),
            ));
            fields.push(field(
                "reusable_resource_ceilings",
                reusable
                    .resource_ceilings
                    .as_ref()
                    .map(format_resource_ceilings)
                    .unwrap_or_else(|| {
                        restricted = true;
                        "restricted/unknown".to_owned()
                    }),
            ));
        }
    }

    (
        format!("action={action} | target={target}"),
        fields,
        (!risks.is_empty() && risks != "restricted/unknown").then_some(risks),
        restricted,
    )
}

fn typed_text_or_unknown(value: &str, restricted: &mut bool) -> String {
    if value.trim().is_empty() {
        *restricted = true;
        "restricted/unknown".to_owned()
    } else {
        safe_text(value, restricted)
    }
}

fn typed_target_or_unknown(value: &str, restricted: &mut bool) -> String {
    if is_windows_absolute_like(value) {
        *restricted = true;
        "[omitted:absolute_path]".to_owned()
    } else {
        typed_text_or_unknown(value, restricted)
    }
}

fn typed_mount_target(value: &str, restricted: &mut bool) -> String {
    typed_target_or_unknown(value, restricted)
}

fn list_or_unknown(values: &[String], restricted: &mut bool) -> String {
    if values.is_empty() {
        *restricted = true;
        return "restricted/unknown".to_owned();
    }
    values
        .iter()
        .map(|value| typed_text_or_unknown(value, restricted))
        .collect::<Vec<_>>()
        .join(",")
}

fn scope_label(scope: ApprovalScopeSnapshot, restricted: &mut bool) -> String {
    match scope {
        ApprovalScopeSnapshot::Unspecified => "unspecified".to_owned(),
        ApprovalScopeSnapshot::Once => "once".to_owned(),
        ApprovalScopeSnapshot::Session => "session".to_owned(),
        ApprovalScopeSnapshot::ExactRule => "exact_rule".to_owned(),
        ApprovalScopeSnapshot::Unknown(_) => {
            *restricted = true;
            "restricted/unknown".to_owned()
        }
    }
}

fn format_resource_ceilings(
    resources: &zen_agent_client::snapshots::ApprovalResourceCeilingsSnapshot,
) -> String {
    format!(
        "memory_bytes={} cpu_millis={} process_count={} timeout_millis={}",
        resources.memory_bytes,
        resources.cpu_millis,
        resources.process_count,
        resources.timeout_millis
    )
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

fn is_windows_absolute_like(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.starts_with("\\\\")
        || value.starts_with("//")
        || (bytes.len() >= 3 && bytes[1] == b':' && matches!(bytes[2], b'/' | b'\\'))
}

fn is_beneath(value: &str, root: Option<&str>) -> bool {
    let normalize = |text: &str| text.replace('\\', "/").to_ascii_lowercase();
    root.filter(|root| !root.trim().is_empty())
        .is_some_and(|root| normalize(value).starts_with(&normalize(root)))
}
