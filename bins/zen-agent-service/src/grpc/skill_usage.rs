use zen_agent_proto::control as wire;

pub(super) fn map_skill_usage_source_snapshot(
    value: &zen_agent_app::SkillUsageSourceSnapshot,
) -> wire::SkillUsageSourceSnapshot {
    wire::SkillUsageSourceSnapshot {
        kind: value.kind.as_str().to_owned(),
        scope: value.scope.as_str().to_owned(),
        stable_name: value.stable_name.clone(),
        version_id: value.version_id.clone(),
        effective: value.effective,
    }
}

pub(super) fn map_skill_reason_descriptor(
    value: &zen_agent_app::SkillReasonDescriptor,
) -> wire::SkillReasonDescriptor {
    let severity = match value.severity {
        zen_agent_app::SkillReasonSeverity::Info => wire::SkillReasonSeverity::Info as i32,
        zen_agent_app::SkillReasonSeverity::Warning => wire::SkillReasonSeverity::Warning as i32,
        zen_agent_app::SkillReasonSeverity::Error => wire::SkillReasonSeverity::Error as i32,
    };
    wire::SkillReasonDescriptor {
        code: value.code.clone(),
        severity,
        safe_message: value.safe_message.clone(),
    }
}

pub(super) fn map_skill_action_capabilities(
    value: &zen_agent_app::SkillActionCapabilities,
) -> wire::SkillActionCapabilities {
    wire::SkillActionCapabilities {
        can_use: value.can_use,
        can_confirm: value.can_confirm,
        can_remove: value.can_remove,
        can_inspect: value.can_inspect,
        primary_action: wire::SkillUsageAction::from_code(value.primary_action.as_str())
            .unwrap_or_default() as i32,
        blocked_summary_code: value.blocked_summary_code.clone(),
    }
}

pub(super) fn map_skill_usage_item_snapshot(
    value: &zen_agent_app::SkillUsageItemSnapshot,
) -> wire::SkillUsageItemSnapshot {
    wire::SkillUsageItemSnapshot {
        skill_name: value.skill_name.clone(),
        display_name: value.display_name.clone(),
        purpose: value.purpose.clone(),
        admission: value.admission.as_str().to_owned(),
        selection: value.selection.as_str().to_owned(),
        last_turn: value.last_turn.as_str().to_owned(),
        last_turn_reason_codes: value.last_turn_reason_codes.clone(),
        sources: value
            .sources
            .iter()
            .map(map_skill_usage_source_snapshot)
            .collect(),
        reason_codes: value.reason_codes.clone(),
        missing_requirement_names: value.missing_requirement_names.clone(),
        primary_action: wire::SkillUsageAction::from_code(value.primary_action.as_str())
            .unwrap_or_default() as i32,
        removal_available: value.removal_available,
        truncated: value.truncated,
        omitted_count: value.omitted_count,
        capabilities: Some(map_skill_action_capabilities(&value.capabilities)),
        reasons: value
            .reasons
            .iter()
            .map(map_skill_reason_descriptor)
            .collect(),
    }
}

pub(super) fn map_session_skill_usage_snapshot(
    value: &zen_agent_app::SessionSkillUsageSnapshot,
) -> wire::SessionSkillUsageSnapshot {
    wire::SessionSkillUsageSnapshot {
        session_id: value.session_id.clone(),
        revision: value.revision,
        daily_use_ui_enabled: value.daily_use_ui_enabled,
        catalog_available: value.catalog_available,
        selection_available: value.selection_available,
        sources_available: value.sources_available,
        evidence_available: value.evidence_available,
        last_turn_id: value.last_turn_id.clone(),
        items: value
            .items
            .iter()
            .map(map_skill_usage_item_snapshot)
            .collect(),
        next_page_token: value.next_page_token.clone(),
        generated_at_unix_secs: value.generated_at_unix_secs,
        truncated: value.truncated,
        omitted_count: value.omitted_count,
    }
}

pub(super) fn map_skill_use_review_snapshot(
    value: &zen_agent_app::SkillUseReviewSnapshot,
) -> wire::SkillUseReviewSnapshot {
    wire::SkillUseReviewSnapshot {
        session_id: value.session_id.clone(),
        skill_name: value.skill_name.clone(),
        expected_revision: Some(value.expected_revision),
        outcome: value.outcome.as_str().to_owned(),
        proposal_id: value.proposal_id.clone(),
        expires_at_unix_secs: value.expires_at_unix_secs,
        purpose: value.purpose.clone(),
        source: value.source.clone(),
        version: value.version.clone(),
        content_identity_digest: value.content_identity_digest.clone(),
        warnings: value.warnings.clone(),
        missing_requirement_names: value.missing_requirement_names.clone(),
        reason_codes: value.reason_codes.clone(),
        primary_action: wire::SkillUsageAction::from_code(value.primary_action.as_str())
            .unwrap_or_default() as i32,
        truncated: value.truncated,
        omitted_count: value.omitted_count,
        capabilities: Some(map_skill_action_capabilities(&value.capabilities)),
        reasons: value
            .reasons
            .iter()
            .map(map_skill_reason_descriptor)
            .collect(),
    }
}

pub(super) fn map_skill_use_mutation_snapshot(
    value: &zen_agent_app::SkillUseMutationSnapshot,
) -> wire::SkillUseMutationSnapshot {
    wire::SkillUseMutationSnapshot {
        session_id: value.session_id.clone(),
        skill_name: value.skill_name.clone(),
        outcome: value.outcome.as_str().to_owned(),
        state: Some(super::map_session_skill_state_snapshot(&value.state)),
        reason_codes: value.reason_codes.clone(),
        primary_action: wire::SkillUsageAction::from_code(value.primary_action.as_str())
            .unwrap_or_default() as i32,
        human_summary: value.human_summary.clone(),
    }
}

pub(super) fn map_usage_error(error: zen_agent_app::SkillUsageError) -> tonic::Status {
    match error.kind() {
        zen_agent_app::SkillUsageErrorKind::InvalidArgument => {
            tonic::Status::invalid_argument(error.reason_code())
        }
        zen_agent_app::SkillUsageErrorKind::NotFound => {
            tonic::Status::not_found(error.reason_code())
        }
        zen_agent_app::SkillUsageErrorKind::Unavailable => {
            tonic::Status::unavailable(error.reason_code())
        }
    }
}
