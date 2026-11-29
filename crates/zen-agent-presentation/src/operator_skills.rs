use zen_agent_client::snapshots::{
    SessionSkillStateSnapshot, SkillCatalogProjectionSnapshot, SkillDailyPlanSnapshot,
    SkillPreviewSnapshot,
};

use crate::{
    block_id_from_parts, semantic_digest_of_redacted_fields, BlockMeta, CollapsePosture,
    PresentationBlock, PresentationDocument, PresentationField, ProjectionSession, Sensitivity,
    StatusBlock, PRESENTATION_SCHEMA_VERSION,
};

/// Projects the Skills operator view from an explicit allowlist. In particular, source roots,
/// linked-file paths, content hashes, free-form summaries, and provider errors never enter it.
pub fn project_operator_skills(
    catalog: &SkillCatalogProjectionSnapshot,
    state: Option<&SessionSkillStateSnapshot>,
    daily: Option<&SkillDailyPlanSnapshot>,
    preview: Option<&SkillPreviewSnapshot>,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let summary_fields = vec![
        field("workspace_id", &catalog.scope.workspace_id),
        field("catalog_generated_at", &catalog.generated_at),
        field("skill_count", catalog.entries.len().to_string()),
        field(
            "session_revision",
            state.map_or(0, |value| value.revision).to_string(),
        ),
    ];
    let mut blocks = vec![status(
        session,
        &["operator", "skills", "summary"],
        "skills_summary",
        "ready",
        "Unified Skills",
        summary_fields,
        vec![],
    )];
    blocks.extend(catalog.entries.iter().map(|entry| {
        let name = entry.identity.stable_name.as_str();
        let daily_item =
            daily.and_then(|plan| plan.items.iter().find(|item| item.stable_name == name));
        let active = state.is_some_and(|value| {
            value
                .active
                .iter()
                .any(|attachment| attachment.stable_skill_name == name)
        });
        let pending = state.map_or(0, |value| {
            value
                .pending
                .iter()
                .filter(|proposal| proposal.stable_skill_name == name)
                .count()
        });
        let selected_preview =
            preview.filter(|value| value.content_identity.stable_skill_name == name);
        let reason_codes = entry
            .reason_codes
            .iter()
            .map(|code| code.as_str().to_owned())
            .collect::<Vec<_>>();
        let mut fields = vec![
            field("availability", entry.availability.as_str()),
            field("runtime_state", &entry.runtime_state),
            field("next_action", entry.next_action.as_str()),
            field("active", active.to_string()),
            field("pending_proposals", pending.to_string()),
        ];
        if let Some(item) = daily_item {
            fields.push(field(
                "requires_confirmation",
                item.requires_confirmation.to_string(),
            ));
            fields.push(field(
                "directly_usable",
                item.is_directly_usable.to_string(),
            ));
        }
        if let Some(value) = selected_preview {
            fields.push(field("preview_posture", value.posture.as_str()));
            fields.push(field("preview_next_action", value.next_action.as_str()));
        }
        status(
            session,
            &["operator", "skills", name],
            "skill",
            entry.availability.as_str(),
            name,
            fields,
            reason_codes,
        )
    }));
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks,
        warnings: vec![],
    }
}

fn field(key: &'static str, value: impl Into<String>) -> PresentationField {
    PresentationField {
        key,
        value: value.into(),
    }
}

fn status(
    session: &mut ProjectionSession,
    id_parts: &[&str],
    category: &'static str,
    state: &str,
    summary: &str,
    fields: Vec<PresentationField>,
    reason_codes: Vec<String>,
) -> PresentationBlock {
    let id = block_id_from_parts(id_parts);
    let mut digest = vec![state, summary];
    for field in &fields {
        digest.extend([field.key, field.value.as_str()]);
    }
    digest.extend(reason_codes.iter().map(String::as_str));
    let update = session.observe_snapshot_block(&id, &semantic_digest_of_redacted_fields(&digest));
    PresentationBlock::Status(StatusBlock {
        meta: BlockMeta {
            id: update.block_id,
            revision: update.revision,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        category,
        state: state.to_owned(),
        summary: summary.to_owned(),
        fields,
        reason_codes,
    })
}

/// Only metadata fields in the operator contract are projected; instructions and raw errors are absent.
pub fn safe_skill_metadata(value: &str) -> String {
    let (redacted, _) = crate::redact_operator_text(value);
    let absolute = redacted.split_whitespace().any(|part| {
        let part = part.trim_matches(['\"', '\'', '(', ')', '[', ']']);
        let bytes = part.as_bytes();
        (part.starts_with('/') && part[1..].contains('/'))
            || part.starts_with("\\\\")
            || part.starts_with("file://")
            || (bytes.len() > 2
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'/' | b'\\'))
    });
    if absolute || redacted.contains("SKILL.md") || redacted.contains("EXECUTABLES.json") {
        return "[omitted:absolute_path]".into();
    }
    let clean = redacted
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>();
    crate::truncate_utf8_prefix(&clean, 1024).0.to_owned()
}
pub fn operator_safe_skill_review(
    value: &zen_agent_client::snapshots::SkillUseReviewSnapshot,
) -> zen_agent_client::snapshots::SkillUseReviewSnapshot {
    let mut value = value.clone();
    value.purpose = safe_skill_metadata(&value.purpose);
    value.source = safe_skill_metadata(&value.source);
    value.version = value.version.as_deref().map(safe_skill_metadata);
    for text in value
        .warnings
        .iter_mut()
        .chain(value.reason_codes.iter_mut())
    {
        *text = safe_skill_metadata(text);
    }
    for name in &mut value.missing_requirement_names {
        *name = safe_skill_requirement_name(name);
    }
    value
}
pub fn operator_safe_skill_usage(
    value: &zen_agent_client::snapshots::SessionSkillUsageSnapshot,
) -> zen_agent_client::snapshots::SessionSkillUsageSnapshot {
    let mut value = value.clone();
    for item in &mut value.items {
        item.display_name = safe_skill_metadata(&item.display_name);
        item.purpose = safe_skill_metadata(&item.purpose);
        for source in &mut item.sources {
            source.stable_name = safe_skill_metadata(&source.stable_name);
            source.version_id = source.version_id.as_deref().map(safe_skill_metadata);
        }
        for name in &mut item.missing_requirement_names {
            *name = safe_skill_requirement_name(name);
        }
        for text in item
            .reason_codes
            .iter_mut()
            .chain(item.last_turn_reason_codes.iter_mut())
        {
            *text = safe_skill_metadata(text);
        }
    }
    value
}
pub fn project_skill_use_review(
    review: &zen_agent_client::snapshots::SkillUseReviewSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let review = operator_safe_skill_review(review);
    let mut fields = vec![
        field("purpose", review.purpose),
        field("source", review.source),
        field(
            "version",
            review.version.unwrap_or_else(|| "unavailable".into()),
        ),
        field(
            "scope",
            "this session, starting with the next submitted turn",
        ),
        field("primary_action", review.primary_action.as_str()),
    ];
    fields.extend(
        review
            .warnings
            .into_iter()
            .map(|text| field("warning", text)),
    );
    fields.extend(
        review
            .missing_requirement_names
            .into_iter()
            .map(|text| field("needs_setup", text)),
    );
    if review.truncated {
        fields.push(field("omitted_count", review.omitted_count.to_string()));
    }
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![status(
            session,
            &["skill_review", &review.session_id, &review.skill_name],
            "skill_review",
            review.outcome.as_str(),
            &review.skill_name,
            fields,
            review.reason_codes,
        )],
        warnings: vec![],
    }
}
pub fn project_skill_usage(
    usage: &zen_agent_client::snapshots::SessionSkillUsageSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    use zen_agent_client::snapshots::{
        SkillUsageLastTurn as Turn, SkillUsageSelection as Selection,
        SkillUsageSourceKind as Source, SkillUsageSourceScope as Scope,
    };
    let usage = operator_safe_skill_usage(usage);
    let mut fields = vec![
        field(
            "revision",
            usage
                .revision
                .map_or("unavailable".into(), |r| r.to_string()),
        ),
        field("daily_use_enabled", usage.daily_use_ui_enabled.to_string()),
        field("catalog_available", usage.catalog_available.to_string()),
        field("selection_available", usage.selection_available.to_string()),
        field("sources_available", usage.sources_available.to_string()),
        field("evidence_available", usage.evidence_available.to_string()),
        field(
            "last_turn",
            usage.last_turn_id.as_deref().unwrap_or("no submitted turn"),
        ),
    ];
    if let Some(token) = &usage.next_page_token {
        fields.push(field("next_page_token", token.clone()));
    }
    if usage.truncated {
        fields.push(field("omitted_count", usage.omitted_count.to_string()));
    }
    let mut blocks = vec![status(
        session,
        &["skill_usage", &usage.session_id],
        "skill_usage_summary",
        if usage.catalog_available && usage.selection_available && usage.evidence_available {
            "ready"
        } else {
            "unavailable"
        },
        "Session skill usage",
        fields,
        vec![],
    )];
    blocks.extend(usage.items.iter().map(|item| {
        let selection = match item.selection {
            Selection::None => "not selected in this session",
            Selection::Current => "selected for this session",
            Selection::Stale => "selection needs a new review",
            Selection::Unavailable => "selection unavailable",
        };
        let turn = match item.last_turn {
            Turn::NoTurn => "no submitted turn",
            Turn::Waiting => "waiting for turn evidence",
            Turn::Used => "used in latest turn",
            Turn::Skipped => "skipped in latest turn",
            Turn::NoRecord => "no recorded use in latest turn",
            Turn::Unavailable => "usage evidence unavailable",
        };
        let mut fields = vec![
            field("admission", item.admission.as_str()),
            field("selection", item.selection.as_str()),
            field("last_turn", item.last_turn.as_str()),
            field("purpose", &item.purpose),
            field(
                "removal_available",
                (usage.daily_use_ui_enabled && item.removal_available).to_string(),
            ),
            field(
                "primary_action",
                if usage.daily_use_ui_enabled {
                    item.primary_action.as_str()
                } else {
                    "none"
                },
            ),
        ];
        for source in &item.sources {
            let kind = match source.kind {
                Source::Session => "confirmed session selection",
                Source::Legacy => "explicit turn selection",
                Source::Lifecycle => "global activation",
            };
            let scope = match source.scope {
                Scope::Session => "session",
                Scope::LastTurn => "last turn",
                Scope::Global => "global",
            };
            fields.push(field(
                "source",
                format!(
                    "{kind} ({scope}): {}",
                    safe_skill_metadata(&source.stable_name)
                ),
            ));
            fields.push(field("source_effective", source.effective.to_string()));
        }
        fields.extend(
            item.last_turn_reason_codes
                .iter()
                .map(|text| field("turn_reason", text)),
        );
        fields.extend(
            item.missing_requirement_names
                .iter()
                .map(|text| field("needs_setup", text)),
        );
        if item.truncated {
            fields.push(field("omitted_count", item.omitted_count.to_string()));
        }
        status(
            session,
            &["skill_usage", &usage.session_id, &item.skill_name],
            "skill_usage",
            item.admission.as_str(),
            &format!(
                "{}: {selection}; {turn}",
                safe_skill_metadata(&item.skill_name)
            ),
            fields,
            item.reason_codes.clone(),
        )
    }));
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks,
        warnings: vec![],
    }
}
pub fn format_skill_operator_document(document: &PresentationDocument) -> String {
    let mut lines = Vec::new();
    for block in &document.blocks {
        if let PresentationBlock::Status(block) = block {
            lines.push(format!("{} | {}", block.summary, block.state));
            lines.extend(
                block
                    .fields
                    .iter()
                    .map(|field| format!("  {}: {}", field.key, field.value)),
            );
            lines.extend(
                block
                    .reason_codes
                    .iter()
                    .map(|reason| format!("  reason: {reason}")),
            );
        }
    }
    lines.join("\n")
}

fn safe_skill_requirement_name(name: &str) -> String {
    if !name.is_empty()
        && name.len() <= 1024
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        name.to_owned()
    } else {
        safe_skill_metadata(name)
    }
}
