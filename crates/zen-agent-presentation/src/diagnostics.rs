use zen_agent_client::snapshots::{SessionDiagnosticsSnapshot, TaskDiagnosticsSnapshot};

use crate::{
    block_id_from_parts, semantic_digest_of_redacted_fields, BlockMeta, CollapsePosture,
    DiagnosticsBlock, PresentationBlock, PresentationDocument, PresentationField,
    ProjectionSession, ProjectionWarning, Sensitivity, PRESENTATION_SCHEMA_VERSION,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderErrorProvenance {
    RawForwarded,
    SafeNormalized,
}

pub fn project_session_diagnostics(
    snapshot: &SessionDiagnosticsSnapshot,
    provenance: ProviderErrorProvenance,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let mut fields = vec![
        field("session_id", &snapshot.session.session_id),
        field("session_state", &snapshot.session.lifecycle_state),
        field("workspace_id", &snapshot.session.workspace_id),
        field(
            "runtime_event_count",
            snapshot.session.runtime_event_count.to_string(),
        ),
        field("last_event_type", &snapshot.session.last_event_type),
        field(
            "consumed_tool_units",
            snapshot.budget_usage.consumed_tool_units.to_string(),
        ),
        field(
            "max_tool_units",
            snapshot.budget_usage.max_tool_units.to_string(),
        ),
    ];
    push_optional(
        &mut fields,
        "context_state",
        snapshot.latest_context_pressure_state.as_deref(),
    );
    push_optional_u32(
        &mut fields,
        "context_used_units",
        snapshot.latest_context_used_units,
    );
    push_optional_u32(
        &mut fields,
        "context_max_units",
        snapshot.latest_context_max_units,
    );
    push_optional(
        &mut fields,
        "active_provider",
        snapshot.active_provider.as_deref(),
    );
    push_optional(
        &mut fields,
        "active_model",
        snapshot.active_model.as_deref(),
    );
    push_optional(
        &mut fields,
        "provider_error_category",
        snapshot.latest_provider_error_category.as_deref(),
    );
    push_optional(
        &mut fields,
        "active_streaming_state",
        snapshot.active_streaming_state.as_deref(),
    );
    push_optional(
        &mut fields,
        "active_tool_calls_state",
        snapshot.active_tool_calls_state.as_deref(),
    );
    push_optional_u32(
        &mut fields,
        "active_max_context_units",
        snapshot.active_max_context_units,
    );
    fields.extend([
        field("latest_tool_name", &snapshot.latest_tool_name),
        field("latest_tool_outcome", &snapshot.latest_tool_outcome),
        field(
            "latest_tool_contract_kind",
            &snapshot.latest_tool_contract_kind,
        ),
        field(
            "latest_tool_not_executed",
            snapshot.latest_tool_not_executed.to_string(),
        ),
    ]);

    let mut warnings = Vec::new();
    let provider_error_omitted = provenance == ProviderErrorProvenance::RawForwarded
        && snapshot.latest_provider_error_message.is_some();
    match provenance {
        ProviderErrorProvenance::SafeNormalized => push_optional(
            &mut fields,
            "provider_error_message",
            snapshot.latest_provider_error_message.as_deref(),
        ),
        ProviderErrorProvenance::RawForwarded if provider_error_omitted => {
            warnings.push(ProjectionWarning::RestrictedOmitted {
                block_kind: "diagnostics.provider_error",
            });
        }
        ProviderErrorProvenance::RawForwarded => {}
    }

    let codes = optional_codes([
        snapshot.latest_provider_error_category.as_deref(),
        snapshot.active_streaming_unsupported_reason.as_deref(),
        snapshot.active_tool_calls_unsupported_reason.as_deref(),
        snapshot.reduction_apply_degraded_reason.as_deref(),
        snapshot.memory_recall_degraded_reason.as_deref(),
        snapshot.learning_degraded_reason.as_deref(),
    ]);
    let block = diagnostics_block(
        session,
        &["diagnostics", "session", &snapshot.session.session_id],
        fields,
        codes,
        provider_error_omitted,
    );
    document(block, warnings)
}

pub fn project_task_diagnostics(
    snapshot: &TaskDiagnosticsSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let mut fields = vec![
        field("task_id", &snapshot.task.task_id),
        field("task_state", &snapshot.task.lifecycle_state),
        field("session_id", &snapshot.task.session_id),
        field("workspace_id", &snapshot.task.workspace_id),
        field(
            "task_event_count",
            snapshot.task.task_event_count.to_string(),
        ),
        field(
            "latest_approval_state",
            snapshot
                .latest_approval
                .as_ref()
                .map(|approval| approval.approval_state.as_str())
                .unwrap_or_default(),
        ),
        field(
            "background_job_count",
            snapshot.background_jobs.len().to_string(),
        ),
        field("tool_call_count", snapshot.tool_calls.len().to_string()),
    ];
    fields.extend(snapshot.background_jobs.iter().map(|job| {
        field(
            "background_job",
            format!("{} {}", job.job_type, job.lifecycle_state),
        )
    }));
    fields.extend(snapshot.tool_calls.iter().map(|call| {
        field(
            "tool_call",
            format!("{} {}", call.tool_name, call.lifecycle_state),
        )
    }));
    fields.extend(snapshot.task_events.iter().map(|event| {
        field(
            "task_event",
            format!("{} {}", event.sequence_no, event.event_type),
        )
    }));
    let block = diagnostics_block(
        session,
        &["diagnostics", "task", &snapshot.task.task_id],
        fields,
        Vec::new(),
        false,
    );
    document(block, Vec::new())
}

fn diagnostics_block(
    session: &mut ProjectionSession,
    id_parts: &[&str],
    fields: Vec<PresentationField>,
    codes: Vec<String>,
    restricted: bool,
) -> DiagnosticsBlock {
    let block_id = block_id_from_parts(id_parts);
    let mut digest_fields = Vec::with_capacity(fields.len() * 2 + codes.len());
    for field in &fields {
        digest_fields.push(field.key);
        digest_fields.push(field.value.as_str());
    }
    digest_fields.extend(codes.iter().map(String::as_str));
    let digest = semantic_digest_of_redacted_fields(&digest_fields);
    let update = session.observe_snapshot_block(&block_id, &digest);
    DiagnosticsBlock {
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
        codes,
        fields,
    }
}

fn optional_codes<'a>(values: impl IntoIterator<Item = Option<&'a str>>) -> Vec<String> {
    values
        .into_iter()
        .flatten()
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

fn push_optional(fields: &mut Vec<PresentationField>, key: &'static str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
        fields.push(field(key, value));
    }
}

fn push_optional_u32(fields: &mut Vec<PresentationField>, key: &'static str, value: Option<u32>) {
    if let Some(value) = value {
        fields.push(field(key, value.to_string()));
    }
}

fn field(key: &'static str, value: impl Into<String>) -> PresentationField {
    PresentationField {
        key,
        value: value.into(),
    }
}

fn document(block: DiagnosticsBlock, warnings: Vec<ProjectionWarning>) -> PresentationDocument {
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![PresentationBlock::Diagnostics(block)],
        warnings,
    }
}
