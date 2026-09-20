use zen_agent_client::snapshots::{
    ControlPlaneStatusSnapshot, ReadinessSnapshot, SkillCatalogProjectionSnapshot,
};

use crate::{
    block_id_from_parts, semantic_digest_of_redacted_fields, BlockMeta, CollapsePosture,
    PresentationBlock, PresentationDocument, PresentationField, ProjectionSession, Sensitivity,
    StatusBlock, PRESENTATION_SCHEMA_VERSION,
};

pub fn project_control_plane_status(
    snapshot: &ControlPlaneStatusSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let mut fields = vec![
        field("service_name", &snapshot.service_name),
        field("crate_version", &snapshot.crate_version),
        field("protocol_version", &snapshot.protocol_version),
        field("phase", &snapshot.phase),
        field(
            "session_store_ready",
            snapshot.session_store_ready.to_string(),
        ),
    ];
    fields.extend(
        snapshot
            .supported_rpcs
            .iter()
            .map(|rpc| field("supported_rpc", rpc)),
    );
    fields.extend(snapshot.remote_registries.iter().map(|registry| {
        field(
            "remote_registry",
            format!(
                "{} | enabled={} | transport={} | latest={} | entries={} | blocked={} | next={}",
                registry.registry_id,
                registry.enabled,
                registry.transport,
                registry
                    .latest_refresh_reason_code
                    .as_deref()
                    .unwrap_or("none"),
                registry.latest_refresh_entry_count,
                registry.latest_refresh_blocked_entry_count,
                registry.next_action.as_deref().unwrap_or("none")
            ),
        )
    }));
    fields.extend(snapshot.remote_staged_proposals.iter().map(|proposal| {
        field(
            "remote_staged_proposal",
            format!(
                "{} | registry={} | entry={} | target={} | state={} | redaction={}",
                proposal.proposal_id,
                proposal.registry_id,
                proposal.entry_id,
                proposal.target_kind,
                proposal.state,
                proposal.redaction_marker
            ),
        )
    }));

    document(StatusBlock {
        meta: snapshot_meta(
            session,
            &["status", "control-plane"],
            &snapshot.status,
            &snapshot.service_name,
            &fields,
            &[],
        ),
        category: "status",
        state: snapshot.status.clone(),
        summary: snapshot.service_name.clone(),
        fields,
        reason_codes: Vec::new(),
    })
}

pub fn project_readiness(
    snapshot: &ReadinessSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let mut fields = vec![
        field("snapshot_id", &snapshot.snapshot_id),
        field("generated_at", &snapshot.generated_at),
        field("workspace_id", &snapshot.workspace_id),
    ];
    if let Some(session_id) = snapshot.session_id.as_deref() {
        fields.push(field("session_id", session_id));
    }
    fields.extend([
        field("ready_count", snapshot.summary.ready_count.to_string()),
        field("warning_count", snapshot.summary.warning_count.to_string()),
        field("blocked_count", snapshot.summary.blocked_count.to_string()),
        field("side_effects", &snapshot.side_effects),
    ]);
    fields.extend(
        snapshot
            .checks
            .iter()
            .filter(|check| matches!(check.state.as_str(), "warning" | "blocked"))
            .map(|check| {
                field(
                    "check",
                    format!(
                        "{} {} {}: {}",
                        check.state, check.check_id, check.reason_code, check.message
                    ),
                )
            }),
    );
    if let Some(sandbox) = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "sandbox.execution" && check.category == "sandbox")
    {
        fields.push(field("sandbox", bounded_sandbox_readiness(sandbox)));
    }
    fields.extend(
        snapshot
            .next_actions
            .iter()
            .map(|action| field("next_action", action)),
    );
    let reason_codes = snapshot
        .checks
        .iter()
        .map(|check| check.reason_code.clone())
        .collect::<Vec<_>>();
    let summary = format!(
        "ready={} warning={} blocked={}",
        snapshot.summary.ready_count,
        snapshot.summary.warning_count,
        snapshot.summary.blocked_count
    );

    document(StatusBlock {
        meta: snapshot_meta(
            session,
            &["status", "readiness", &snapshot.snapshot_id],
            &snapshot.overall_state,
            &summary,
            &fields,
            &reason_codes,
        ),
        category: "readiness",
        state: snapshot.overall_state.clone(),
        summary,
        fields,
        reason_codes,
    })
}

fn bounded_sandbox_readiness(
    check: &zen_agent_client::snapshots::ReadinessCheckSnapshot,
) -> String {
    let evidence = serde_json::from_str::<serde_json::Value>(&check.evidence_json)
        .unwrap_or(serde_json::Value::Null);
    let label = |key: &str, allowed: &[&str]| {
        evidence
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|value| allowed.contains(value))
            .unwrap_or("unknown")
            .to_owned()
    };
    let epoch = evidence
        .get("runtime_epoch")
        .and_then(serde_json::Value::as_u64)
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_owned());
    format!(
        "backend={} authority={} schema={} epoch={} breaker={} incidents={} image={} cli={} daemon={} broker={} recovery={}",
        label("backend", &["docker", "windows_native", "linux_native"]),
        label("authority_store_state", &["ready", "unavailable", "unknown"]),
        label("authority_schema", &["v0.20.0-m6"]),
        epoch,
        label("audit_breaker_state", &["closed", "open", "unknown"]),
        evidence
            .get("unresolved_incidents")
            .and_then(serde_json::Value::as_u64)
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_owned()),
        label("image_state", &["available", "stale", "unavailable", "unknown"]),
        label("docker_cli_state", &["ready", "unavailable", "unknown"]),
        label("docker_daemon_state", &["ready", "unavailable", "unknown"]),
        label("output_broker_state", &["ready", "unavailable", "unknown"]),
        label("startup_recovery_state", &["complete", "incomplete", "unknown"]),
    )
}

pub fn project_skill_catalog_status(
    snapshot: &SkillCatalogProjectionSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let summary_fields = vec![
        field("catalog_generated_at", &snapshot.generated_at),
        field("catalog_workspace", &snapshot.scope.workspace_id),
    ];
    let mut blocks = vec![PresentationBlock::Status(StatusBlock {
        meta: snapshot_meta(
            session,
            &["status", "skill-catalog", "summary"],
            "ready",
            "Unified Skills",
            &summary_fields,
            &[],
        ),
        category: "skill_catalog_summary",
        state: "ready".to_owned(),
        summary: "Unified Skills".to_owned(),
        fields: summary_fields,
        reason_codes: Vec::new(),
    })];
    blocks.extend(snapshot.entries.iter().map(|entry| {
        let reason_codes = entry
            .reason_codes
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect::<Vec<_>>();
        let fields = vec![
            field("availability", entry.availability.as_str()),
            field(
                "reason",
                reason_codes.first().map(String::as_str).unwrap_or("none"),
            ),
            field("next_action", entry.next_action.as_str()),
        ];
        PresentationBlock::Status(StatusBlock {
            meta: snapshot_meta(
                session,
                &[
                    "status",
                    "skill-catalog",
                    entry.identity.stable_name.as_str(),
                ],
                entry.availability.as_str(),
                entry.identity.stable_name.as_str(),
                &fields,
                &reason_codes,
            ),
            category: "skill_catalog",
            state: entry.availability.as_str().to_owned(),
            summary: entry.identity.stable_name.clone(),
            fields,
            reason_codes,
        })
    }));
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks,
        warnings: Vec::new(),
    }
}

fn field(key: &'static str, value: impl Into<String>) -> PresentationField {
    PresentationField {
        key,
        value: value.into(),
    }
}

fn snapshot_meta(
    session: &mut ProjectionSession,
    id_parts: &[&str],
    state: &str,
    summary: &str,
    fields: &[PresentationField],
    reason_codes: &[String],
) -> BlockMeta {
    let block_id = block_id_from_parts(id_parts);
    let mut digest_fields = Vec::with_capacity(2 + fields.len() * 2 + reason_codes.len());
    digest_fields.push(state);
    digest_fields.push(summary);
    for field in fields {
        digest_fields.push(field.key);
        digest_fields.push(field.value.as_str());
    }
    digest_fields.extend(reason_codes.iter().map(String::as_str));
    let digest = semantic_digest_of_redacted_fields(&digest_fields);
    let update = session.observe_snapshot_block(&block_id, &digest);
    BlockMeta {
        id: update.block_id,
        revision: update.revision,
        stream_key: None,
        sequence_no: None,
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    }
}

fn document(block: StatusBlock) -> PresentationDocument {
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![PresentationBlock::Status(block)],
        warnings: Vec::new(),
    }
}
