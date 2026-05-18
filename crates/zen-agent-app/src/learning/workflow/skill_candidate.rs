use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceOutcome, ExperienceRecord, LearningSignalKind, ProfileFact, ProfileFactKind,
    ProfileFactState, SkillCandidate, SkillCandidateContentBlock, SkillCandidateId,
    SkillCandidateRiskLabel, SkillCandidateSourceKind, SkillCandidateSourceLink,
    SkillCandidateState,
};

use crate::learning::snapshot::{
    SkillCandidateContentBlockSnapshot, SkillCandidateSnapshot, SkillCandidateSourceSnapshot,
};

pub(crate) fn derive_skill_candidate_update(
    existing: Option<SkillCandidate>,
    experience: &ExperienceRecord,
    active_profile_facts: &[ProfileFact],
    task_input_text: &str,
    now: OffsetDateTime,
) -> Option<SkillCandidate> {
    let lower = task_input_text.to_ascii_lowercase();

    if experience
        .signals
        .iter()
        .any(|signal| signal.kind == LearningSignalKind::ApprovalDenied)
    {
        let source_links = build_source_links(experience, active_profile_facts);
        let proposed_blocks = vec![SkillCandidateContentBlock {
            title: "Review gate".to_owned(),
            content: "Ask for explicit operator review before repeating previously denied actions."
                .to_owned(),
        }];
        return Some(merge_or_create_candidate(
            existing,
            "skill-candidate:risk_pattern:approval-denied:HIGH".to_owned(),
            "Approval risk checklist".to_owned(),
            "A recent experience ended with an operator denial and should remain review-only."
                .to_owned(),
            proposed_blocks,
            source_links,
            SkillCandidateRiskLabel::High,
            SkillCandidateState::Proposed,
            80,
            now,
        ));
    }

    if experience.outcome == ExperienceOutcome::Succeeded
        && lower.contains("concise")
        && lower.contains("plan")
        && (lower.contains("cargo test") || lower.contains("workspace"))
    {
        let source_links = build_source_links(experience, active_profile_facts);
        let proposed_blocks = vec![SkillCandidateContentBlock {
            title: "Planning workflow".to_owned(),
            content: "Prefer concise implementation plans and include focused validation commands."
                .to_owned(),
        }];
        let experience_count = existing.as_ref().map(count_experience_sources).unwrap_or(0) + 1;
        let state = if experience_count >= 2 {
            SkillCandidateState::NeedsReview
        } else {
            SkillCandidateState::Proposed
        };
        let confidence = if experience_count >= 2 { 75 } else { 60 };
        return Some(merge_or_create_candidate(
            existing,
            "skill-candidate:task_pattern:concise-plan-validation:LOW".to_owned(),
            "Concise implementation planning workflow".to_owned(),
            "Repeated successful planning tasks ask for concise plans with validation.".to_owned(),
            proposed_blocks,
            source_links,
            SkillCandidateRiskLabel::Low,
            state,
            confidence,
            now,
        ));
    }

    None
}

pub(crate) fn derive_skill_candidate_dedupe_key(
    experience: &ExperienceRecord,
    task_input_text: &str,
) -> Option<String> {
    let lower = task_input_text.to_ascii_lowercase();
    if experience
        .signals
        .iter()
        .any(|signal| signal.kind == LearningSignalKind::ApprovalDenied)
    {
        Some("skill-candidate:risk_pattern:approval-denied:HIGH".to_owned())
    } else if experience.outcome == ExperienceOutcome::Succeeded
        && lower.contains("concise")
        && lower.contains("plan")
        && (lower.contains("cargo test") || lower.contains("workspace"))
    {
        Some("skill-candidate:task_pattern:concise-plan-validation:LOW".to_owned())
    } else {
        None
    }
}

pub(crate) fn build_skill_candidate_snapshot(candidate: SkillCandidate) -> SkillCandidateSnapshot {
    SkillCandidateSnapshot {
        skill_candidate_id: candidate.skill_candidate_id.0.to_string(),
        dedupe_key: candidate.dedupe_key,
        title: candidate.title,
        rationale: candidate.rationale,
        proposed_blocks: candidate
            .proposed_blocks
            .into_iter()
            .map(|block| SkillCandidateContentBlockSnapshot {
                title: block.title,
                content: block.content,
            })
            .collect(),
        source_links: candidate
            .source_links
            .into_iter()
            .map(|source| SkillCandidateSourceSnapshot {
                source_kind: source.source_kind.as_str().to_owned(),
                source_id: source.source_id,
            })
            .collect(),
        risk_label: candidate.risk_label.as_str().to_owned(),
        state: candidate.state.as_str().to_owned(),
        confidence: candidate.confidence,
        review_decision: candidate.review_decision.map(|decision| decision.decision),
    }
}

fn build_source_links(
    experience: &ExperienceRecord,
    active_profile_facts: &[ProfileFact],
) -> Vec<SkillCandidateSourceLink> {
    let mut links = vec![SkillCandidateSourceLink::experience(
        experience.experience_id.clone(),
    )];
    for fact in active_profile_facts {
        if fact.state == ProfileFactState::Active
            && matches!(
                fact.kind,
                ProfileFactKind::Preference | ProfileFactKind::Workspace
            )
        {
            let link = SkillCandidateSourceLink::profile_fact(fact.profile_fact_id.clone());
            if !links.iter().any(|existing| existing == &link) {
                links.push(link);
            }
        }
    }
    links
}

fn merge_or_create_candidate(
    existing: Option<SkillCandidate>,
    dedupe_key: String,
    title: String,
    rationale: String,
    proposed_blocks: Vec<SkillCandidateContentBlock>,
    source_links: Vec<SkillCandidateSourceLink>,
    risk_label: SkillCandidateRiskLabel,
    state: SkillCandidateState,
    confidence: u8,
    now: OffsetDateTime,
) -> SkillCandidate {
    match existing {
        Some(candidate)
            if matches!(
                candidate.state,
                SkillCandidateState::Accepted
                    | SkillCandidateState::Rejected
                    | SkillCandidateState::Archived
            ) =>
        {
            candidate
        }
        Some(mut candidate) => {
            for link in source_links {
                if !candidate
                    .source_links
                    .iter()
                    .any(|existing| existing == &link)
                {
                    candidate.source_links.push(link);
                }
            }
            candidate.title = title;
            candidate.rationale = rationale;
            candidate.proposed_blocks = proposed_blocks;
            candidate.risk_label = risk_label;
            candidate.state = state;
            candidate.confidence = candidate.confidence.max(confidence).min(95);
            candidate.updated_at = now;
            candidate
        }
        None => SkillCandidate {
            skill_candidate_id: SkillCandidateId(Uuid::new_v4()),
            dedupe_key,
            title,
            rationale,
            proposed_blocks,
            source_links,
            risk_label,
            state,
            confidence,
            review_decision: None,
            created_at: now,
            updated_at: now,
        },
    }
}

fn count_experience_sources(candidate: &SkillCandidate) -> usize {
    candidate
        .source_links
        .iter()
        .filter(|source| source.source_kind == SkillCandidateSourceKind::ExperienceRecord)
        .count()
}
