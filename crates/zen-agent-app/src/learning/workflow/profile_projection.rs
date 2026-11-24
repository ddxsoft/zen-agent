use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceRecord, ExperienceRecordId, LearningSignalKind, ProfileFact, ProfileFactId,
    ProfileFactKind, ProfileFactScope, ProfileFactState, UserId,
};

pub(crate) fn derive_profile_fact_update(
    owner_id: UserId,
    workspace_id: &str,
    existing: Option<ProfileFact>,
    experience: &ExperienceRecord,
    task_input_text: &str,
    now: OffsetDateTime,
) -> Option<ProfileFact> {
    let lower = task_input_text.to_ascii_lowercase();
    let derived = if lower.contains("concise") && lower.contains("plan") {
        Some((
            "preference.output.concise_plans",
            ProfileFactKind::Preference,
            ProfileFactScope::User,
            None,
            "Prefer concise implementation plans.",
        ))
    } else if experience
        .signals
        .iter()
        .any(|signal| signal.kind == LearningSignalKind::ApprovalDenied)
    {
        Some((
            "risk.approval.denied_actions",
            ProfileFactKind::Risk,
            ProfileFactScope::User,
            None,
            "Treat previously denied actions as requiring explicit operator review.",
        ))
    } else if lower.contains("cargo test")
        || lower.contains("pytest")
        || lower.contains("workspace")
    {
        Some((
            "workspace.default.validation_commands",
            ProfileFactKind::Workspace,
            ProfileFactScope::Workspace,
            Some(workspace_id.to_owned()),
            "Use known validation commands before completion.",
        ))
    } else {
        None
    };

    let (profile_key, kind, scope, workspace_id, value) = derived?;
    match existing {
        Some(existing)
            if matches!(
                existing.state,
                ProfileFactState::Disabled | ProfileFactState::Reset
            ) =>
        {
            None
        }
        Some(mut existing) => {
            let source_id = experience.experience_id.clone();
            let already_present = existing
                .source_experience_ids
                .iter()
                .any(|item| item == &source_id);
            if !already_present {
                existing.source_experience_ids.push(source_id);
            }
            existing.kind = kind;
            existing.scope = scope;
            existing.workspace_id = workspace_id;
            existing.value = value.to_owned();
            existing.stable_evidence_count = existing.source_experience_ids.len() as u32;
            existing.state = if existing.stable_evidence_count >= 2 {
                ProfileFactState::Active
            } else {
                ProfileFactState::Candidate
            };
            existing.confidence = match existing.stable_evidence_count {
                0 => 0,
                1 => 50,
                2 => 75,
                count => (75 + ((count - 2) * 5)).min(95) as u8,
            };
            existing.explanation =
                build_explanation(profile_key, existing.source_experience_ids.as_slice());
            existing.updated_at = now;
            Some(existing)
        }
        None => Some(ProfileFact {
            profile_fact_id: ProfileFactId(Uuid::new_v4()),
            owner_id,
            profile_key: profile_key.to_owned(),
            workspace_id,
            kind,
            scope,
            state: ProfileFactState::Candidate,
            value: value.to_owned(),
            explanation: build_explanation(
                profile_key,
                std::slice::from_ref(&experience.experience_id),
            ),
            confidence: 50,
            stable_evidence_count: 1,
            source_experience_ids: vec![experience.experience_id.clone()],
            disabled_reason: None,
            reset_at: None,
            created_at: now,
            updated_at: now,
        }),
    }
}

fn build_explanation(profile_key: &str, source_experience_ids: &[ExperienceRecordId]) -> String {
    let sources = source_experience_ids
        .iter()
        .map(|id| id.0.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!("Profile fact {profile_key} derived from source experience ids: {sources}")
}
