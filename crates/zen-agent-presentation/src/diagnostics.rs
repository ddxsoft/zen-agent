use zen_agent_client::snapshots::{
    AggregatedDiagnosticsSnapshot, SessionDiagnosticsSnapshot, TaskDiagnosticsSnapshot,
};

use crate::{
    block_id_from_parts, semantic_digest_of_redacted_fields, BlockMeta, CollapsePosture,
    DiagnosticsBlock, PresentationBlock, PresentationDocument, PresentationField,
    ProjectionSession, ProjectionWarning, Sensitivity, PRESENTATION_SCHEMA_VERSION,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderErrorCategory {
    Authentication,
    RateLimited,
    Timeout,
    Transport,
    InvalidResponse,
    Unsupported,
    PromptTooLong,
    Overloaded,
    Billing,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafeProviderError {
    pub category: ProviderErrorCategory,
    pub code: &'static str,
    pub summary: &'static str,
    pub retryable: bool,
}

pub fn safe_provider_error(category: &str) -> SafeProviderError {
    use ProviderErrorCategory::*;
    let (category, code, summary, retryable) = match category {
        "auth_missing" => (
            Authentication,
            "provider.auth_missing",
            "Provider credentials are not configured",
            false,
        ),
        "auth_rejected" => (
            Authentication,
            "provider.auth_rejected",
            "Provider credentials were rejected",
            false,
        ),
        "rate_limited" => (
            RateLimited,
            "provider.rate_limited",
            "Provider rate limit reached",
            true,
        ),
        "timeout" => (
            Timeout,
            "provider.timeout",
            "Provider request timed out",
            true,
        ),
        "http_error" => (
            Transport,
            "provider.http_error",
            "Provider request failed",
            false,
        ),
        "http_408" => (
            Transport,
            "provider.http_408",
            "Provider request timed out",
            true,
        ),
        "http_500" => (
            Transport,
            "provider.http_500",
            "Provider service is temporarily unavailable",
            true,
        ),
        "http_502" => (
            Transport,
            "provider.http_502",
            "Provider service is temporarily unavailable",
            true,
        ),
        "http_503" => (
            Transport,
            "provider.http_503",
            "Provider service is temporarily unavailable",
            true,
        ),
        "http_504" => (
            Transport,
            "provider.http_504",
            "Provider service is temporarily unavailable",
            true,
        ),
        "schema_mismatch" => (
            InvalidResponse,
            "provider.schema_mismatch",
            "Provider response was invalid",
            false,
        ),
        "unsupported_capability" => (
            Unsupported,
            "provider.unsupported_capability",
            "Requested provider capability is unsupported",
            false,
        ),
        "prompt_too_long" => (
            PromptTooLong,
            "provider.prompt_too_long",
            "Prompt exceeds provider limits",
            false,
        ),
        "overloaded" => (
            Overloaded,
            "provider.overloaded",
            "Provider is temporarily overloaded",
            true,
        ),
        "billing" => (
            Billing,
            "provider.billing",
            "Provider billing or quota requires attention",
            false,
        ),
        _ => (
            Unknown,
            "provider_error.unknown",
            "Provider request failed",
            false,
        ),
    };
    SafeProviderError {
        category,
        code,
        summary,
        retryable,
    }
}

pub fn project_safe_session_diagnostics(
    snapshot: &SessionDiagnosticsSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let mut fields = vec![
        safe_field("session_id", &snapshot.session.session_id),
        safe_field("session_state", &snapshot.session.lifecycle_state),
        safe_field("workspace_id", &snapshot.session.workspace_id),
        field(
            "runtime_event_count",
            snapshot.session.runtime_event_count.to_string(),
        ),
        safe_field("last_event_type", &snapshot.session.last_event_type),
        field(
            "consumed_tool_units",
            snapshot.budget_usage.consumed_tool_units.to_string(),
        ),
        field(
            "max_tool_units",
            snapshot.budget_usage.max_tool_units.to_string(),
        ),
    ];
    push_safe_optional(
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
    push_safe_optional(
        &mut fields,
        "active_streaming_state",
        snapshot.active_streaming_state.as_deref(),
    );
    push_safe_optional(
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
        safe_field("latest_tool_name", &snapshot.latest_tool_name),
        safe_field("latest_tool_outcome", &snapshot.latest_tool_outcome),
        safe_field(
            "latest_tool_contract_kind",
            &snapshot.latest_tool_contract_kind,
        ),
        field(
            "latest_tool_not_executed",
            snapshot.latest_tool_not_executed.to_string(),
        ),
    ]);

    let mut codes = Vec::new();
    if let Some(category) = snapshot.latest_provider_error_category.as_deref() {
        let safe = safe_provider_error(category);
        fields.extend([
            field("provider_error_code", safe.code),
            field("provider_error_summary", safe.summary),
            field("provider_error_retryable", safe.retryable.to_string()),
        ]);
        codes.push(safe.code.to_owned());
    }
    let restricted = [
        snapshot.latest_provider_error_message.as_deref(),
        snapshot.latest_provider_error_note.as_deref(),
        snapshot.latest_provider_error_provider.as_deref(),
        snapshot.latest_provider_error_model.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|value| !value.is_empty());
    let warnings = if restricted {
        fields.push(field("provider_error_detail", "[restricted omitted]"));
        vec![ProjectionWarning::RestrictedOmitted {
            block_kind: "diagnostics.provider_error",
        }]
    } else {
        Vec::new()
    };
    let block = diagnostics_block(
        session,
        &["diagnostics", "safe-session", &snapshot.session.session_id],
        fields,
        codes,
        restricted,
    );
    document(block, warnings)
}

pub fn project_safe_aggregated_diagnostics(
    snapshot: &AggregatedDiagnosticsSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let mut fields = vec![safe_field("scope_kind", &snapshot.scope_kind)];
    for (key, value) in [
        ("session_id", snapshot.session_id.as_deref()),
        ("goal_id", snapshot.goal_id.as_deref()),
        ("channel_adapter_id", snapshot.channel_adapter_id.as_deref()),
        ("active_goal_id", snapshot.active_goal_id.as_deref()),
        ("latest_task_id", snapshot.latest_task_id.as_deref()),
        (
            "latest_channel_adapter_id",
            snapshot.latest_channel_adapter_id.as_deref(),
        ),
        (
            "latest_channel_thread_id",
            snapshot.latest_channel_thread_id.as_deref(),
        ),
        (
            "latest_channel_message_id",
            snapshot.latest_channel_message_id.as_deref(),
        ),
        (
            "latest_channel_delivery_state",
            snapshot.latest_channel_delivery_state.as_deref(),
        ),
        (
            "latest_memory_evidence_chunk_id",
            snapshot.latest_memory_evidence_chunk_id.as_deref(),
        ),
        (
            "latest_memory_evidence_lifecycle_state",
            snapshot.latest_memory_evidence_lifecycle_state.as_deref(),
        ),
        (
            "latest_learning_intent_kind",
            snapshot.latest_learning_intent_kind.as_deref(),
        ),
        (
            "latest_learning_intent_state",
            snapshot.latest_learning_intent_state.as_deref(),
        ),
        (
            "latest_scheduled_automation_run_id",
            snapshot.latest_scheduled_automation_run_id.as_deref(),
        ),
        (
            "latest_scheduled_automation_state",
            snapshot.latest_scheduled_automation_state.as_deref(),
        ),
    ] {
        push_safe_optional(&mut fields, key, value);
    }
    for (key, value) in [
        ("follow_up_count", snapshot.follow_up_count),
        ("ready_follow_up_count", snapshot.ready_follow_up_count),
        ("watch_trigger_count", snapshot.watch_trigger_count),
        ("goal_memory_link_count", snapshot.goal_memory_link_count),
        (
            "memory_evidence_chunk_count",
            snapshot.memory_evidence_chunk_count,
        ),
        (
            "memory_evidence_pending_review_count",
            snapshot.memory_evidence_pending_review_count,
        ),
        ("learning_intent_count", snapshot.learning_intent_count),
        (
            "pending_learning_intent_count",
            snapshot.pending_learning_intent_count,
        ),
        ("tool_registered_count", snapshot.tool_registered_count),
        ("tool_visible_count", snapshot.tool_visible_count),
        ("tool_conflict_count", snapshot.tool_conflict_count),
        ("schedule_intent_count", snapshot.schedule_intent_count),
        (
            "pending_schedule_intent_count",
            snapshot.pending_schedule_intent_count,
        ),
        ("recurring_trigger_count", snapshot.recurring_trigger_count),
        (
            "due_recurring_trigger_count",
            snapshot.due_recurring_trigger_count,
        ),
        (
            "scheduled_automation_run_count",
            snapshot.scheduled_automation_run_count,
        ),
    ] {
        fields.push(field(key, value.to_string()));
    }
    if !snapshot.degraded_sections.is_empty() {
        let degraded = snapshot
            .degraded_sections
            .iter()
            .map(|value| safe_text(value))
            .collect::<Vec<_>>()
            .join(",");
        fields.push(field("degraded_sections", degraded));
    }
    let restricted = !snapshot.toolsets.is_empty()
        || snapshot
            .goal_memory_links
            .iter()
            .any(|link| !link.source_description.is_empty());
    let warnings = if restricted {
        fields.push(field("restricted_detail", "[restricted omitted]"));
        vec![ProjectionWarning::RestrictedOmitted {
            block_kind: "diagnostics.aggregate_detail",
        }]
    } else {
        Vec::new()
    };
    let block = diagnostics_block(
        session,
        &["diagnostics", "safe-aggregate"],
        fields,
        Vec::new(),
        restricted,
    );
    document(block, warnings)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderErrorProvenance {
    RawForwarded,
}

pub fn project_session_diagnostics(
    snapshot: &SessionDiagnosticsSnapshot,
    _provenance: ProviderErrorProvenance,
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
    let provider_error_omitted = snapshot.latest_provider_error_message.is_some();
    if provider_error_omitted {
        warnings.push(ProjectionWarning::RestrictedOmitted {
            block_kind: "diagnostics.provider_error",
        });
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

fn push_safe_optional(fields: &mut Vec<PresentationField>, key: &'static str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
        fields.push(safe_field(key, value));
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

fn safe_field(key: &'static str, value: &str) -> PresentationField {
    field(key, safe_text(value))
}

fn safe_text(value: &str) -> String {
    let without_controls = value
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>();
    crate::redact_operator_text(&without_controls).0
}

fn document(block: DiagnosticsBlock, warnings: Vec<ProjectionWarning>) -> PresentationDocument {
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![PresentationBlock::Diagnostics(block)],
        warnings,
    }
}
