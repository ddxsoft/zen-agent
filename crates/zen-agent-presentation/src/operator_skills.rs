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
