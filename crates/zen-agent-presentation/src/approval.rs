use unicode_width::UnicodeWidthChar;
use zen_agent_client::snapshots::{
    ApprovalRequestSnapshot, ApprovalScopeSnapshot, SandboxApprovalProtocolSnapshot,
};

use crate::{
    block_id_from_parts, redact_conversation_text, redact_operator_text,
    semantic_digest_of_redacted_fields, ApprovalBlock, BlockMeta, CollapsePosture,
    PresentationBlock, PresentationDocument, ProjectionSession, ProjectionWarning, Sensitivity,
    PRESENTATION_SCHEMA_VERSION,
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

    let action = if exact.fixed_program.is_some()
        && exact.safe_action.starts_with("native.program.run:")
    {
        safe_fixed_program_text(&exact.safe_action, &mut restricted)
    } else {
        typed_text_or_unknown(&exact.safe_action, &mut restricted)
    };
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
        field("network", &network),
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

    let mut summary = format!("action={action} | target={target}");
    if let Some(fp) = exact.fixed_program.as_ref() {
        let program_id = safe_fixed_program_text(&fp.program_id, &mut restricted);
        let display_name = safe_fixed_program_text(&fp.display_name, &mut restricted);
        let subcommand = safe_fixed_program_text(&fp.subcommand, &mut restricted);
        let classification = typed_text_or_unknown(&fp.classification, &mut restricted);
        let argv = if fp.argv.is_empty() {
            "none".to_owned()
        } else {
            safe_fixed_program_text(&fp.argv.join(" "), &mut restricted)
        };
        let cwd = safe_fixed_program_text(&fp.cwd, &mut restricted);
        let env_names = format_env_name_list(&fp.env_names, &mut restricted);
        let secret_names = format_env_name_list(&fp.secret_names, &mut restricted);
        let fp_network = if fp.network.trim().is_empty() {
            network.clone()
        } else {
            safe_fixed_program_text(&fp.network, &mut restricted)
        };
        let isolation = if fp.isolation.trim().is_empty() {
            "host native, no network namespace".to_owned()
        } else {
            safe_fixed_program_text(&fp.isolation, &mut restricted)
        };
        let registry_digest = typed_text_or_unknown(&fp.registry_digest, &mut restricted);
        summary.push_str(&format!(
            " | program={program_id} {subcommand} | isolation={isolation}"
        ));
        if fp.classification == "write" {
            summary.push_str(" | once-only write");
        }
        fields.push(field("program_id", program_id));
        fields.push(field("display_name", display_name));
        fields.push(field("subcommand", subcommand));
        fields.push(field("classification", classification));
        for (key, maybe_value) in [
            ("intent_id", fp.intent_id.as_deref()),
            ("recovery_of", fp.recovery_of.as_deref()),
            ("prior_unknown_run_id", fp.prior_unknown_run_id.as_deref()),
            (
                "prior_unknown_started_at",
                fp.prior_unknown_started_at.as_deref(),
            ),
            (
                "idempotency_key_prefix",
                fp.idempotency_key_prefix.as_deref(),
            ),
        ] {
            if let Some(raw) = maybe_value.filter(|value| !value.trim().is_empty()) {
                fields.push(field(key, safe_fixed_program_text(raw, &mut restricted)));
            }
        }
        fields.push(field("argv", argv));
        fields.push(field("cwd", cwd));
        fields.push(field("env_names", env_names));
        fields.push(field("secret_names", secret_names));
        fields.push(field("fixed_program_network", fp_network));
        fields.push(field("isolation", isolation));
        fields.push(field("timeout_secs", fp.timeout_secs.to_string()));
        fields.push(field("registry_digest", registry_digest));
    }

    (
        summary,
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

fn is_valid_env_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 128
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

fn format_env_name_list(names: &[String], restricted: &mut bool) -> String {
    if names.is_empty() {
        return "none".to_owned();
    }
    if names.iter().all(|name| is_valid_env_name(name)) {
        names.join(", ")
    } else {
        *restricted = true;
        "restricted/unknown".to_owned()
    }
}

fn safe_fixed_program_text(value: &str, restricted: &mut bool) -> String {
    if value.trim().is_empty() {
        *restricted = true;
        return "restricted/unknown".to_owned();
    }
    let (safe, redacted) = redact_conversation_text(value);
    *restricted |= redacted;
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

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_client::snapshots::{
        ApprovalEnvironmentPolicySnapshot, ApprovalMountSnapshot, ApprovalResourceCeilingsSnapshot,
        FixedProgramApprovalPresentationSnapshot, TypedApprovalSummarySnapshot,
    };

    #[test]
    fn fixed_program_approval_renders_all_required_fields_and_redacts_secrets() {
        let mut session = ProjectionSession::new("fixed-program-test");
        let snapshot = ApprovalRequestSnapshot {
            approval_request_id: "req-1".to_owned(),
            task_id: "task-1".to_owned(),
            approval_state: "pending".to_owned(),
            requested_action: "native.program.run:anim:read".to_owned(),
            reason: "sandbox.fixed_program.read".to_owned(),
            resolution_note: String::new(),
            command: None,
            path: None,
            workspace_root: Some("/workspace".to_owned()),
            authorization_root: Some("/workspace".to_owned()),
            working_directory: Some("/workspace".to_owned()),
            sandbox_profile_name: "windows_native".to_owned(),
            estimated_tool_units: 1,
            risk_reason: "read,process_execute".to_owned(),
            pattern_key: String::new(),
            operator_explanation: String::new(),
            remembered_decision_state: String::new(),
            sandbox_approval: Some(SandboxApprovalProtocolSnapshot {
                execution_summary: Some(TypedApprovalSummarySnapshot {
                    safe_action: "native.program.run:anim:read".to_owned(),
                    target: "bound sandbox operation".to_owned(),
                    workspace_id: "ws-1".to_owned(),
                    operation_family: "fixed_program".to_owned(),
                    risks: vec!["read".to_owned(), "process_execute".to_owned()],
                    policy_revision: "v0.30.0-fixed-program-readonly-v1".to_owned(),
                    backend: "windows_native".to_owned(),
                    bounded_attestation: "sha256:plan".to_owned(),
                    resource_identity_changed: false,
                    mounts: vec![ApprovalMountSnapshot {
                        target: "/workspace".to_owned(),
                        access: "read_only".to_owned(),
                    }],
                    network_mode: "none".to_owned(),
                    environment_policy: Some(ApprovalEnvironmentPolicySnapshot {
                        name: "names_only".to_owned(),
                        digest: "sha256:env".to_owned(),
                    }),
                    resource_ceilings: Some(ApprovalResourceCeilingsSnapshot {
                        memory_bytes: 512 * 1024 * 1024,
                        cpu_millis: 1000,
                        process_count: 32,
                        timeout_millis: 30_000,
                    }),
                    expires_at: "2030-01-01T00:00:00Z".to_owned(),
                    execution_state: "pending".to_owned(),
                    breaker_state: "closed".to_owned(),
                    fixed_program: Some(FixedProgramApprovalPresentationSnapshot {
                        program_id: "anim".to_owned(),
                        display_name: "Animation CLI".to_owned(),
                        subcommand: "pipeline status".to_owned(),
                        classification: "read".to_owned(),
                        argv: vec![
                            "anim".to_owned(),
                            "--json".to_owned(),
                            "pipeline".to_owned(),
                            "status".to_owned(),
                            "--note=Bearer sk-secret-value-123456".to_owned(),
                        ],
                        cwd: "/workspace".to_owned(),
                        env_names: vec!["ANIMATION_ENV".to_owned()],
                        secret_names: vec!["ANIMATION_TOKEN".to_owned()],
                        network: "127.0.0.1:43120".to_owned(),
                        isolation: "host native, no network namespace".to_owned(),
                        timeout_secs: 30,
                        registry_digest: "sha256:regdigest".to_owned(),
                        intent_id: None,
                        recovery_of: None,
                        prior_unknown_run_id: None,
                        prior_unknown_started_at: None,
                        idempotency_key_prefix: None,
                    }),
                }),
                reusable_scope_summary: None,
                legal_scopes: vec![ApprovalScopeSnapshot::Once, ApprovalScopeSnapshot::Session],
                requested_scope: ApprovalScopeSnapshot::Once,
                effective_scope: ApprovalScopeSnapshot::Unspecified,
                origin: "local_interactive".to_owned(),
                sandbox_readiness: None,
            }),
        };

        let doc = project_approval(&snapshot, &mut session);
        let PresentationBlock::Approval(block) = &doc.blocks[0] else {
            panic!("expected approval block");
        };
        let get = |k| {
            block
                .fields
                .iter()
                .find(|f| f.key == k)
                .map(|f| f.value.as_str())
        };
        assert_eq!(get("program_id"), Some("anim"));
        assert_eq!(get("display_name"), Some("Animation CLI"));
        assert_eq!(get("subcommand"), Some("pipeline status"));
        assert_eq!(get("classification"), Some("read"));
        assert_eq!(get("cwd"), Some("/workspace"));
        assert_eq!(get("env_names"), Some("ANIMATION_ENV"));
        assert_eq!(get("secret_names"), Some("ANIMATION_TOKEN"));
        assert_eq!(get("fixed_program_network"), Some("127.0.0.1:43120"));
        assert_eq!(
            get("isolation"),
            Some("host native, no network namespace")
        );
        assert_eq!(get("timeout_secs"), Some("30"));
        assert_eq!(get("registry_digest"), Some("sha256:regdigest"));
        assert!(block.summary.contains("host native, no network namespace"));
        let serialized = format!("{block:?}");
        assert!(!serialized.contains("sk-secret-value-123456"));
    }

    #[test]
    fn fixed_program_preserves_secret_env_var_names_and_benign_metadata_sensitivity() {
        let mut session = ProjectionSession::new("fixed-program-sensitivity");
        let snapshot = ApprovalRequestSnapshot {
            approval_request_id: "req-2".to_owned(),
            task_id: "task-2".to_owned(),
            approval_state: "pending".to_owned(),
            requested_action: "native.program.run:secret-cli:read".to_owned(),
            reason: "sandbox.fixed_program.read".to_owned(),
            resolution_note: String::new(),
            command: None,
            path: None,
            workspace_root: Some("/workspace".to_owned()),
            authorization_root: Some("/workspace".to_owned()),
            working_directory: Some("/workspace".to_owned()),
            sandbox_profile_name: "windows_native".to_owned(),
            estimated_tool_units: 1,
            risk_reason: "read,process_execute".to_owned(),
            pattern_key: String::new(),
            operator_explanation: String::new(),
            remembered_decision_state: String::new(),
            sandbox_approval: Some(SandboxApprovalProtocolSnapshot {
                execution_summary: Some(TypedApprovalSummarySnapshot {
                    safe_action: "native.program.run:secret-cli:read".to_owned(),
                    target: "bound sandbox operation".to_owned(),
                    workspace_id: "ws-1".to_owned(),
                    operation_family: "fixed_program".to_owned(),
                    risks: vec!["read".to_owned(), "process_execute".to_owned()],
                    policy_revision: "v0.30.0-fixed-program-readonly-v1".to_owned(),
                    backend: "windows_native".to_owned(),
                    bounded_attestation: "sha256:plan".to_owned(),
                    resource_identity_changed: false,
                    mounts: vec![ApprovalMountSnapshot {
                        target: "/workspace".to_owned(),
                        access: "read_only".to_owned(),
                    }],
                    network_mode: "none".to_owned(),
                    environment_policy: Some(ApprovalEnvironmentPolicySnapshot {
                        name: "names_only".to_owned(),
                        digest: "sha256:env".to_owned(),
                    }),
                    resource_ceilings: Some(ApprovalResourceCeilingsSnapshot {
                        memory_bytes: 512 * 1024 * 1024,
                        cpu_millis: 1000,
                        process_count: 32,
                        timeout_millis: 30_000,
                    }),
                    expires_at: "2030-01-01T00:00:00Z".to_owned(),
                    execution_state: "pending".to_owned(),
                    breaker_state: "closed".to_owned(),
                    fixed_program: Some(FixedProgramApprovalPresentationSnapshot {
                        program_id: "secret-cli".to_owned(),
                        display_name: "Secret CLI".to_owned(),
                        subcommand: "echo-secret".to_owned(),
                        classification: "read".to_owned(),
                        argv: vec![
                            "secret-cli".to_owned(),
                            "--json".to_owned(),
                            "echo-secret".to_owned(),
                        ],
                        cwd: "/workspace".to_owned(),
                        env_names: vec!["BFF_CONFIG_PATH".to_owned()],
                        secret_names: vec![
                            "BFF_API_KEY".to_owned(),
                            "APP_SECRET".to_owned(),
                            "DB_PASSWORD".to_owned(),
                        ],
                        network: "none".to_owned(),
                        isolation: "host native, no network namespace".to_owned(),
                        timeout_secs: 30,
                        registry_digest: "sha256:regdigest".to_owned(),
                        intent_id: None,
                        recovery_of: None,
                        prior_unknown_run_id: None,
                        prior_unknown_started_at: None,
                        idempotency_key_prefix: None,
                    }),
                }),
                reusable_scope_summary: None,
                legal_scopes: vec![ApprovalScopeSnapshot::Once, ApprovalScopeSnapshot::Session],
                requested_scope: ApprovalScopeSnapshot::Once,
                effective_scope: ApprovalScopeSnapshot::Unspecified,
                origin: "local_interactive".to_owned(),
                sandbox_readiness: None,
            }),
        };

        let doc = project_approval(&snapshot, &mut session);
        let PresentationBlock::Approval(block) = &doc.blocks[0] else {
            panic!("expected approval block");
        };
        assert_eq!(block.meta.sensitivity, Sensitivity::OperatorSafe);
        let get = |k| {
            block
                .fields
                .iter()
                .find(|f| f.key == k)
                .map(|f| f.value.as_str())
        };
        assert_eq!(get("program_id"), Some("secret-cli"));
        assert_eq!(get("display_name"), Some("Secret CLI"));
        assert_eq!(get("subcommand"), Some("echo-secret"));
        assert_eq!(
            get("secret_names"),
            Some("BFF_API_KEY, APP_SECRET, DB_PASSWORD")
        );

        let mut tainted = snapshot;
        tainted
            .sandbox_approval
            .as_mut()
            .unwrap()
            .execution_summary
            .as_mut()
            .unwrap()
            .fixed_program
            .as_mut()
            .unwrap()
            .argv = vec!["secret-cli".to_owned(), "token=sk-secret123".to_owned()];
        let tainted_doc = project_approval(&tainted, &mut session);
        let PresentationBlock::Approval(tainted_block) = &tainted_doc.blocks[0] else {
            panic!("expected approval block");
        };
        assert_eq!(
            tainted_block.meta.sensitivity,
            Sensitivity::RestrictedOmitted
        );
        assert!(!format!("{tainted_block:?}").contains("sk-secret123"));
    }

    #[test]
    fn fixed_program_write_and_recovery_fields_project_as_operator_safe() {
        let mut session = ProjectionSession::new("fixed-program-write-recovery");
        let snapshot = ApprovalRequestSnapshot {
            approval_request_id: "req-write-1".to_owned(),
            task_id: "task-write-1".to_owned(),
            approval_state: "pending".to_owned(),
            requested_action: "native.program.run:anim:write".to_owned(),
            reason: "sandbox.fixed_program.write".to_owned(),
            resolution_note: String::new(),
            command: None,
            path: None,
            workspace_root: Some("/workspace".to_owned()),
            authorization_root: Some("/workspace".to_owned()),
            working_directory: Some("/workspace".to_owned()),
            sandbox_profile_name: "windows_native".to_owned(),
            estimated_tool_units: 1,
            risk_reason: "process_execute,workspace_write".to_owned(),
            pattern_key: String::new(),
            operator_explanation: String::new(),
            remembered_decision_state: String::new(),
            sandbox_approval: Some(SandboxApprovalProtocolSnapshot {
                execution_summary: Some(TypedApprovalSummarySnapshot {
                    safe_action: "native.program.run:anim:write".to_owned(),
                    target: "bound sandbox operation".to_owned(),
                    workspace_id: "ws-1".to_owned(),
                    operation_family: "fixed_program".to_owned(),
                    risks: vec![
                        "process_execute".to_owned(),
                        "workspace_write".to_owned(),
                    ],
                    policy_revision: "v0.30.1-fixed-program-write-v1".to_owned(),
                    backend: "windows_native".to_owned(),
                    bounded_attestation: "sha256:plan".to_owned(),
                    resource_identity_changed: false,
                    mounts: vec![ApprovalMountSnapshot {
                        target: "/workspace".to_owned(),
                        access: "read_write".to_owned(),
                    }],
                    network_mode: "none".to_owned(),
                    environment_policy: Some(ApprovalEnvironmentPolicySnapshot {
                        name: "names_only".to_owned(),
                        digest: "sha256:env".to_owned(),
                    }),
                    resource_ceilings: Some(ApprovalResourceCeilingsSnapshot {
                        memory_bytes: 512 * 1024 * 1024,
                        cpu_millis: 1000,
                        process_count: 32,
                        timeout_millis: 30_000,
                    }),
                    expires_at: "2030-01-01T00:00:00Z".to_owned(),
                    execution_state: "pending".to_owned(),
                    breaker_state: "closed".to_owned(),
                    fixed_program: Some(FixedProgramApprovalPresentationSnapshot {
                        program_id: "anim".to_owned(),
                        display_name: "Animation CLI".to_owned(),
                        subcommand: "pipeline resume".to_owned(),
                        classification: "write".to_owned(),
                        argv: vec![
                            "anim".to_owned(),
                            "--json".to_owned(),
                            "pipeline".to_owned(),
                            "resume".to_owned(),
                        ],
                        cwd: "/workspace".to_owned(),
                        env_names: vec!["ANIMATION_ENV".to_owned()],
                        secret_names: vec!["ANIMATION_TOKEN".to_owned()],
                        network: "none".to_owned(),
                        isolation: "host native, no network namespace".to_owned(),
                        timeout_secs: 30,
                        registry_digest: "sha256:regdigest".to_owned(),
                        intent_id: Some("intent_31".to_owned()),
                        recovery_of: Some("run_unknown_1".to_owned()),
                        prior_unknown_run_id: Some("run_unknown_1".to_owned()),
                        prior_unknown_started_at: Some("2026-12-14T00:00:00Z".to_owned()),
                        idempotency_key_prefix: Some("idem01...".to_owned()),
                    }),
                }),
                reusable_scope_summary: None,
                legal_scopes: vec![ApprovalScopeSnapshot::Once],
                requested_scope: ApprovalScopeSnapshot::Once,
                effective_scope: ApprovalScopeSnapshot::Unspecified,
                origin: "local_interactive".to_owned(),
                sandbox_readiness: None,
            }),
        };

        let doc = project_approval(&snapshot, &mut session);
        let PresentationBlock::Approval(block) = &doc.blocks[0] else {
            panic!("expected approval block");
        };
        assert_eq!(block.meta.sensitivity, Sensitivity::OperatorSafe);
        assert!(block.summary.contains("once-only write"));
        let get = |k| {
            block
                .fields
                .iter()
                .find(|f| f.key == k)
                .map(|f| f.value.as_str())
        };
        assert_eq!(get("classification"), Some("write"));
        assert_eq!(get("intent_id"), Some("intent_31"));
        assert_eq!(get("recovery_of"), Some("run_unknown_1"));
        assert_eq!(get("prior_unknown_run_id"), Some("run_unknown_1"));
        assert_eq!(
            get("prior_unknown_started_at"),
            Some("2026-12-14T00:00:00Z")
        );
        assert_eq!(get("idempotency_key_prefix"), Some("idem01..."));
    }
}
