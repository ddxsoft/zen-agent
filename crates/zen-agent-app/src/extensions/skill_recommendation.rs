use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use super::catalog_snapshot::{
    SkillCatalogEntryIdentitySnapshot, SkillCatalogProjection, SkillCatalogScopeMetadata,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAvailability, SkillName, SkillReasonCode,
    SkillRecommendationPosture, WorkspaceId,
};
use zen_agent_ports::SkillSemanticRetrieverPort;

pub const DEFAULT_SKILL_RECOMMENDATION_LIMIT: u32 = 5;
pub const MAX_SKILL_RECOMMENDATION_LIMIT: u32 = 20;
pub const MAX_SKILL_RECOMMENDATION_PROMPT_BYTES: usize = 4096;
pub const MAX_ACTIVE_SKILL_NAME_BYTES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecommendSkillsRequest {
    pub prompt_preview: String,
    pub session_id: Option<String>,
    pub active_skill_names: Vec<String>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedRecommendSkillsRequest {
    prompt_preview: String,
    session_id: Option<String>,
    active_skill_names: Vec<String>,
    limit: u32,
}

impl ValidatedRecommendSkillsRequest {
    pub fn prompt_preview(&self) -> &str {
        &self.prompt_preview
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn active_skill_names(&self) -> &[String] {
        &self.active_skill_names
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillRecommendationValidationError {
    EmptyPrompt,
    PromptTooLarge {
        actual_bytes: usize,
        maximum_bytes: usize,
    },
    InvalidLimit {
        actual: u32,
        minimum: u32,
        maximum: u32,
    },
    InvalidActiveSkillName {
        maximum_bytes: usize,
    },
}

impl std::fmt::Display for SkillRecommendationValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyPrompt => {
                formatter.write_str("skill recommendation prompt must not be empty")
            }
            Self::PromptTooLarge {
                actual_bytes,
                maximum_bytes,
            } => write!(
                formatter,
                "skill recommendation prompt is {actual_bytes} bytes; maximum is {maximum_bytes}"
            ),
            Self::InvalidLimit {
                actual,
                minimum,
                maximum,
            } => write!(
                formatter,
                "skill recommendation limit {actual} is outside {minimum}..={maximum}"
            ),
            Self::InvalidActiveSkillName { maximum_bytes } => write!(
                formatter,
                "active skill name must use [A-Za-z0-9._-] and be at most {maximum_bytes} bytes"
            ),
        }
    }
}

impl std::error::Error for SkillRecommendationValidationError {}

pub fn validate_recommend_skills_request(
    request: RecommendSkillsRequest,
) -> Result<ValidatedRecommendSkillsRequest, SkillRecommendationValidationError> {
    let prompt_preview = request.prompt_preview.trim().to_owned();
    if prompt_preview.is_empty() {
        return Err(SkillRecommendationValidationError::EmptyPrompt);
    }
    if prompt_preview.len() > MAX_SKILL_RECOMMENDATION_PROMPT_BYTES {
        return Err(SkillRecommendationValidationError::PromptTooLarge {
            actual_bytes: prompt_preview.len(),
            maximum_bytes: MAX_SKILL_RECOMMENDATION_PROMPT_BYTES,
        });
    }
    let limit = if request.limit == 0 {
        DEFAULT_SKILL_RECOMMENDATION_LIMIT
    } else {
        request.limit
    };
    if !(1..=MAX_SKILL_RECOMMENDATION_LIMIT).contains(&limit) {
        return Err(SkillRecommendationValidationError::InvalidLimit {
            actual: limit,
            minimum: 1,
            maximum: MAX_SKILL_RECOMMENDATION_LIMIT,
        });
    }
    let active_skill_names = request
        .active_skill_names
        .into_iter()
        .map(|name| name.trim().to_lowercase())
        .filter(|name| !name.is_empty())
        .map(|name| {
            if is_valid_active_skill_name(&name) {
                Ok(name)
            } else {
                Err(SkillRecommendationValidationError::InvalidActiveSkillName {
                    maximum_bytes: MAX_ACTIVE_SKILL_NAME_BYTES,
                })
            }
        })
        .collect::<Result<BTreeSet<_>, _>>()?
        .into_iter()
        .collect();
    Ok(ValidatedRecommendSkillsRequest {
        prompt_preview,
        session_id: request.session_id,
        active_skill_names,
        limit,
    })
}

fn is_valid_active_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_ACTIVE_SKILL_NAME_BYTES
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRecommendationTextScore {
    pub name_matched: bool,
    pub matched_tags: u32,
    pub category_matched: bool,
    pub matched_description_terms: u32,
    pub relevance_score: u32,
}

pub fn score_skill_recommendation_text(
    prompt_preview: &str,
    stable_name: &str,
    display_name: &str,
    category: &str,
    tags: &[String],
    description: &str,
) -> SkillRecommendationTextScore {
    let normalized_query = normalize_text(prompt_preview);
    let compact_query = compact_text(prompt_preview);
    let terms = query_terms(prompt_preview);

    let name_matched = value_matches_query(stable_name, &normalized_query, &compact_query)
        || value_matches_query(display_name, &normalized_query, &compact_query);
    let matched_tags = tags
        .iter()
        .map(|tag| normalize_text(tag))
        .filter(|tag| !tag.is_empty())
        .collect::<BTreeSet<_>>()
        .iter()
        .filter(|tag| {
            field_matches_terms_or_compact(tag, &normalized_query, &terms, &compact_query)
        })
        .count() as u32;
    let category_matched =
        field_matches_terms_or_compact(category, &normalized_query, &terms, &compact_query);
    let description_terms = description_terms(description);
    let matched_description_terms = terms
        .iter()
        .filter(|term| !is_stop_word(term) && description_terms.contains(*term))
        .count() as u32;

    let name_score = u32::from(name_matched) * 40;
    let tag_score = (matched_tags * 15).min(30);
    let category_score = u32::from(category_matched) * 15;
    let description_score = (matched_description_terms * 5).min(25);
    let relevance_score = (name_score + tag_score + category_score + description_score).min(100);

    SkillRecommendationTextScore {
        name_matched,
        matched_tags,
        category_matched,
        matched_description_terms,
        relevance_score,
    }
}

fn contains_word_bounded_phrase(normalized_query: &str, normalized_value: &str) -> bool {
    if normalized_query.is_empty() || normalized_value.is_empty() {
        return false;
    }
    if normalized_query == normalized_value {
        return true;
    }
    let padded_query = format!(" {normalized_query} ");
    let padded_value = format!(" {normalized_value} ");
    padded_query.contains(&padded_value)
}

fn value_matches_query(value: &str, normalized_query: &str, compact_query: &str) -> bool {
    let normalized_value = normalize_text(value);
    if normalized_value.is_empty() {
        return false;
    }
    contains_word_bounded_phrase(normalized_query, &normalized_value)
        || (contains_non_ascii(value) && compact_query.contains(&compact_text(value)))
}

fn field_matches_terms_or_compact(
    value: &str,
    normalized_query: &str,
    query_terms: &BTreeSet<String>,
    compact_query: &str,
) -> bool {
    let normalized_value = normalize_text(value);
    if normalized_value.is_empty() {
        return false;
    }
    if query_terms.contains(&normalized_value)
        || contains_word_bounded_phrase(normalized_query, &normalized_value)
    {
        return true;
    }
    let compact_value = compact_text(value);
    (contains_non_ascii(value) && compact_query.contains(&compact_value))
        || (normalized_value.contains(' ')
            && compact_value.len() >= 4
            && compact_query.contains(&compact_value))
}

fn normalize_text(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .map(|character| {
            if character.is_alphanumeric() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn compact_text(value: &str) -> String {
    normalize_text(value)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

fn extract_terms_with_cjk_bigrams(text: &str) -> BTreeSet<String> {
    let mut terms = BTreeSet::new();
    for raw in normalize_text(text).split_whitespace() {
        if raw.is_empty() {
            continue;
        }
        terms.insert(raw.to_owned());
        if !raw.is_ascii() {
            let mut cjk_run = Vec::new();
            let mut ascii_run = String::new();
            for ch in raw.chars() {
                if is_cjk(ch) {
                    if !ascii_run.is_empty() {
                        terms.insert(std::mem::take(&mut ascii_run));
                    }
                    cjk_run.push(ch);
                } else {
                    if cjk_run.len() >= 2 {
                        for pair in cjk_run.windows(2) {
                            terms.insert(pair.iter().collect());
                        }
                    }
                    cjk_run.clear();
                    ascii_run.push(ch);
                }
            }
            if !ascii_run.is_empty() {
                terms.insert(ascii_run);
            }
            if cjk_run.len() >= 2 {
                for pair in cjk_run.windows(2) {
                    terms.insert(pair.iter().collect());
                }
            }
        }
    }
    terms
}

fn query_terms(prompt_preview: &str) -> BTreeSet<String> {
    extract_terms_with_cjk_bigrams(prompt_preview)
}

fn description_terms(description: &str) -> BTreeSet<String> {
    extract_terms_with_cjk_bigrams(description)
        .into_iter()
        .filter(|term| !is_stop_word(term))
        .collect()
}

fn is_stop_word(term: &str) -> bool {
    matches!(
        term,
        "a" | "an"
            | "the"
            | "for"
            | "to"
            | "of"
            | "in"
            | "on"
            | "at"
            | "by"
            | "as"
            | "be"
            | "is"
            | "are"
            | "was"
            | "were"
            | "and"
            | "or"
            | "with"
            | "from"
            | "this"
            | "that"
            | "it"
            | "use"
            | "help"
            | "me"
    )
}

fn contains_non_ascii(value: &str) -> bool {
    !value.is_ascii()
}
pub fn skill_effectiveness_adjustment(
    snapshot: &zen_agent_domain::SkillEffectivenessFeedbackSnapshot,
) -> i32 {
    match &snapshot.posture {
        zen_agent_domain::SkillEffectivenessPosture::InsufficientData => 0,
        zen_agent_domain::SkillEffectivenessPosture::Healthy => 5,
        zen_agent_domain::SkillEffectivenessPosture::NeedsReview => -5,
        zen_agent_domain::SkillEffectivenessPosture::ConsiderDisable => -10,
        zen_agent_domain::SkillEffectivenessPosture::Unknown(_) => 0,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillRecommendationEntrySnapshot {
    identity: SkillCatalogEntryIdentitySnapshot,
    display_name: String,
    description: String,
    category: String,
    tags: Vec<String>,
    relevance_score: u32,
    effectiveness_adjustment: i32,
    effectiveness: Option<zen_agent_domain::SkillEffectivenessFeedbackSnapshot>,
    final_score: u32,
    posture: SkillRecommendationPosture,
    reason_codes: Vec<SkillReasonCode>,
    human_summary: String,
    availability: SkillAvailability,
    next_action: SkillActionReasonCode,
}

impl SkillRecommendationEntrySnapshot {
    pub fn identity(&self) -> &SkillCatalogEntryIdentitySnapshot {
        &self.identity
    }

    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn category(&self) -> &str {
        &self.category
    }

    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    pub fn relevance_score(&self) -> u32 {
        self.relevance_score
    }

    pub fn effectiveness_adjustment(&self) -> i32 {
        self.effectiveness_adjustment
    }
    pub fn effectiveness(&self) -> Option<&zen_agent_domain::SkillEffectivenessFeedbackSnapshot> {
        self.effectiveness.as_ref()
    }

    pub fn final_score(&self) -> u32 {
        self.final_score
    }

    pub fn posture(&self) -> &SkillRecommendationPosture {
        &self.posture
    }

    pub fn reason_codes(&self) -> &[SkillReasonCode] {
        &self.reason_codes
    }

    pub fn human_summary(&self) -> &str {
        &self.human_summary
    }

    pub fn availability(&self) -> &SkillAvailability {
        &self.availability
    }

    pub fn next_action(&self) -> &SkillActionReasonCode {
        &self.next_action
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillRecommendationOmittedCounts {
    recommended: u32,
    already_active: u32,
    setup_needed: u32,
    blocked: u32,
}

impl SkillRecommendationOmittedCounts {
    pub fn recommended(&self) -> u32 {
        self.recommended
    }

    pub fn already_active(&self) -> u32 {
        self.already_active
    }

    pub fn setup_needed(&self) -> u32 {
        self.setup_needed
    }

    pub fn blocked(&self) -> u32 {
        self.blocked
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillRecommendationSnapshot {
    catalog_scope: SkillCatalogScopeMetadata,
    catalog_generated_at: time::OffsetDateTime,
    entries: Vec<SkillRecommendationEntrySnapshot>,
    matched_count: u32,
    returned_count: u32,
    omitted_counts: SkillRecommendationOmittedCounts,
    reason_codes: Vec<SkillReasonCode>,
    human_summary: String,
    next_action: Option<SkillActionReasonCode>,
    unknown_active_skill_names: Vec<String>,
    omitted_unknown_active_skill_count: u32,
}

impl SkillRecommendationSnapshot {
    pub fn catalog_scope(&self) -> &SkillCatalogScopeMetadata {
        &self.catalog_scope
    }

    pub fn catalog_generated_at(&self) -> time::OffsetDateTime {
        self.catalog_generated_at
    }

    pub fn entries(&self) -> &[SkillRecommendationEntrySnapshot] {
        &self.entries
    }

    pub fn matched_count(&self) -> u32 {
        self.matched_count
    }

    pub fn returned_count(&self) -> u32 {
        self.returned_count
    }

    pub fn omitted_counts(&self) -> &SkillRecommendationOmittedCounts {
        &self.omitted_counts
    }

    pub fn reason_codes(&self) -> &[SkillReasonCode] {
        &self.reason_codes
    }

    pub fn human_summary(&self) -> &str {
        &self.human_summary
    }

    pub fn next_action(&self) -> Option<&SkillActionReasonCode> {
        self.next_action.as_ref()
    }

    pub fn unknown_active_skill_names(&self) -> &[String] {
        &self.unknown_active_skill_names
    }

    pub fn omitted_unknown_active_skill_count(&self) -> u32 {
        self.omitted_unknown_active_skill_count
    }
}

pub fn evaluate_skill_recommendations(
    request: &ValidatedRecommendSkillsRequest,
    catalog: &SkillCatalogProjection,
) -> SkillRecommendationSnapshot {
    evaluate_recommendations(request, catalog, &BTreeMap::new())
}

pub(crate) async fn recommend_skills_with_semantic_retriever(
    request: &ValidatedRecommendSkillsRequest,
    catalog: &SkillCatalogProjection,
    workspace_id: &WorkspaceId,
    retriever: Option<&dyn SkillSemanticRetrieverPort>,
) -> SkillRecommendationSnapshot {
    let mut scores: BTreeMap<SkillName, f32> = BTreeMap::new();
    if let Some(retriever) = retriever {
        let candidates: BTreeSet<_> = catalog
            .entries()
            .iter()
            .filter_map(|entry| SkillName::parse(entry.identity().stable_name()).ok())
            .collect();
        if !candidates.is_empty() {
            let names: Vec<_> = candidates.iter().cloned().collect();
            if let Ok(Ok(ranking)) = tokio::time::timeout(
                Duration::from_millis(500),
                retriever.rank_skills(workspace_id, request.prompt_preview(), &names),
            )
            .await
            {
                for (name, score) in ranking {
                    if score.is_finite() && score > 0.0 && candidates.contains(&name) {
                        let score = score.min(1.0);
                        scores
                            .entry(name)
                            .and_modify(|best| *best = best.max(score))
                            .or_insert(score);
                    }
                }
            }
        }
    }
    evaluate_recommendations(request, catalog, &scores)
}

fn evaluate_recommendations(
    request: &ValidatedRecommendSkillsRequest,
    catalog: &SkillCatalogProjection,
    semantic_scores: &BTreeMap<SkillName, f32>,
) -> SkillRecommendationSnapshot {
    let catalog_stable_names = catalog
        .entries()
        .iter()
        .map(|entry| normalize_skill_name(entry.identity().stable_name()))
        .collect::<BTreeSet<_>>();
    let unknown_active_names = request
        .active_skill_names()
        .iter()
        .map(|name| normalize_skill_name(name))
        .filter(|name| !name.is_empty() && !catalog_stable_names.contains(name))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let omitted_unknown_active_skill_count = unknown_active_names.len().saturating_sub(20) as u32;
    let unknown_active_skill_names = unknown_active_names
        .into_iter()
        .take(20)
        .collect::<Vec<_>>();
    let active_names = request
        .active_skill_names()
        .iter()
        .map(|name| normalize_skill_name(name))
        .collect::<BTreeSet<_>>();

    let mut reason_codes = Vec::new();
    if !unknown_active_skill_names.is_empty() || omitted_unknown_active_skill_count > 0 {
        reason_codes.push(SkillReasonCode::RecommendationUnknownActiveSkill);
    }

    let mut entries = catalog
        .entries()
        .iter()
        .filter_map(|entry| {
            let text_score = score_skill_recommendation_text(
                request.prompt_preview(),
                entry.identity().stable_name(),
                entry.display_name(),
                entry.category(),
                entry.tags(),
                entry.description(),
            );
            let semantic_score = if semantic_scores.is_empty() {
                0.0
            } else {
                SkillName::parse(entry.identity().stable_name())
                    .ok()
                    .and_then(|name| semantic_scores.get(&name).copied())
                    .unwrap_or_default()
            };
            let relevance_score = if semantic_scores.is_empty() {
                text_score.relevance_score
            } else {
                (0.65 * text_score.relevance_score as f32 + 35.0 * semantic_score).round() as u32
            };
            if relevance_score == 0 {
                return None;
            }
            let is_active =
                active_names.contains(&normalize_skill_name(entry.identity().stable_name()));
            let posture = if is_active {
                SkillRecommendationPosture::AlreadyActive
            } else if entry.availability() == &SkillAvailability::Ready && entry.is_attachable() {
                SkillRecommendationPosture::Recommended
            } else if entry.availability() == &SkillAvailability::SetupNeeded {
                SkillRecommendationPosture::SetupNeeded
            } else {
                SkillRecommendationPosture::Blocked
            };
            let effectiveness_adjustment = entry
                .effectiveness()
                .feedback()
                .map(skill_effectiveness_adjustment)
                .unwrap_or(0);
            let final_score =
                (relevance_score as i32 + effectiveness_adjustment).clamp(0, 100) as u32;
            let mut entry_reasons = matched_reason_codes(&text_score);
            if semantic_score > 0.0 {
                entry_reasons.push(SkillReasonCode::RecommendationSemanticMatched);
            }
            if effectiveness_adjustment > 0 {
                push_unique(
                    &mut entry_reasons,
                    SkillReasonCode::RecommendationEffectivenessPositive,
                );
            } else if effectiveness_adjustment < 0 {
                push_unique(
                    &mut entry_reasons,
                    SkillReasonCode::RecommendationEffectivenessNegative,
                );
            }
            if is_active {
                push_unique(
                    &mut entry_reasons,
                    SkillReasonCode::RecommendationAlreadyActive,
                );
            }
            for reason in entry.reason_codes() {
                push_unique(&mut entry_reasons, reason.clone());
            }
            let next_action = match posture {
                SkillRecommendationPosture::Recommended => {
                    SkillActionReasonCode::UseRecommendedSkill
                }
                SkillRecommendationPosture::AlreadyActive => SkillActionReasonCode::KeepActiveSkill,
                SkillRecommendationPosture::SetupNeeded | SkillRecommendationPosture::Blocked => {
                    entry.next_action().clone()
                }
                SkillRecommendationPosture::Unknown(_) => entry.next_action().clone(),
            };
            Some(SkillRecommendationEntrySnapshot {
                identity: entry.identity().clone(),
                display_name: entry.display_name().to_owned(),
                description: entry.description().to_owned(),
                category: entry.category().to_owned(),
                tags: entry.tags().to_vec(),
                relevance_score,
                effectiveness_adjustment,
                effectiveness: entry.effectiveness().feedback().cloned(),
                final_score,
                posture: posture.clone(),
                reason_codes: entry_reasons.clone(),
                human_summary: entry_summary(&posture, &text_score, entry_reasons.first()),
                availability: entry.availability().clone(),
                next_action,
            })
        })
        .collect::<Vec<_>>();

    entries.sort_by(compare_recommendation_entries);
    let matched_count = entries.len() as u32;
    let limit = request.limit() as usize;
    let omitted_entries = entries.iter().skip(limit).collect::<Vec<_>>();
    let omitted_counts = omitted_counts_for(&omitted_entries);
    if !omitted_entries.is_empty() {
        push_unique(
            &mut reason_codes,
            SkillReasonCode::RecommendationOmittedByLimit,
        );
    }
    entries.truncate(limit);

    if catalog.entries().is_empty() {
        reason_codes = vec![SkillReasonCode::RecommendationCatalogEmpty];
        return snapshot(
            catalog,
            entries,
            matched_count,
            omitted_counts,
            reason_codes,
            "No skills are available to recommend.".to_owned(),
            None,
            unknown_active_skill_names,
            omitted_unknown_active_skill_count,
        );
    }

    if matched_count == 0 {
        reason_codes.extend([
            SkillReasonCode::RecommendationNoRelevantSkill,
            SkillReasonCode::RecommendationFallbackSkipped,
        ]);
        return snapshot(
            catalog,
            entries,
            matched_count,
            omitted_counts,
            reason_codes,
            "No reliable skill recommendation is available.".to_owned(),
            Some(SkillActionReasonCode::NoReliableRecommendation),
            unknown_active_skill_names,
            omitted_unknown_active_skill_count,
        );
    }

    let human_summary = recommendation_summary(&entries, matched_count);
    snapshot(
        catalog,
        entries,
        matched_count,
        omitted_counts,
        reason_codes,
        human_summary,
        None,
        unknown_active_skill_names,
        omitted_unknown_active_skill_count,
    )
}

fn snapshot(
    catalog: &SkillCatalogProjection,
    entries: Vec<SkillRecommendationEntrySnapshot>,
    matched_count: u32,
    omitted_counts: SkillRecommendationOmittedCounts,
    reason_codes: Vec<SkillReasonCode>,
    human_summary: String,
    next_action: Option<SkillActionReasonCode>,
    unknown_active_skill_names: Vec<String>,
    omitted_unknown_active_skill_count: u32,
) -> SkillRecommendationSnapshot {
    SkillRecommendationSnapshot {
        catalog_scope: catalog.scope().to_metadata(),
        catalog_generated_at: catalog.generated_at(),
        returned_count: entries.len() as u32,
        entries,
        matched_count,
        omitted_counts,
        reason_codes,
        human_summary,
        next_action,
        unknown_active_skill_names,
        omitted_unknown_active_skill_count,
    }
}

fn matched_reason_codes(text_score: &SkillRecommendationTextScore) -> Vec<SkillReasonCode> {
    let mut reasons = Vec::new();
    if text_score.name_matched {
        reasons.push(SkillReasonCode::RecommendationNameMatched);
    }
    if text_score.matched_tags > 0 {
        reasons.push(SkillReasonCode::RecommendationTagMatched);
    }
    if text_score.category_matched {
        reasons.push(SkillReasonCode::RecommendationCategoryMatched);
    }
    if text_score.matched_description_terms > 0 {
        reasons.push(SkillReasonCode::RecommendationDescriptionMatched);
    }
    reasons
}

fn compare_recommendation_entries(
    left: &SkillRecommendationEntrySnapshot,
    right: &SkillRecommendationEntrySnapshot,
) -> Ordering {
    posture_rank(&left.posture)
        .cmp(&posture_rank(&right.posture))
        .then_with(|| right.final_score.cmp(&left.final_score))
        .then_with(|| right.relevance_score.cmp(&left.relevance_score))
        .then_with(|| {
            left.identity
                .stable_name()
                .cmp(right.identity.stable_name())
        })
        .then_with(|| {
            source_rank(left.identity.source_kind()).cmp(&source_rank(right.identity.source_kind()))
        })
        .then_with(|| left.identity.root_label().cmp(right.identity.root_label()))
        .then_with(|| {
            left.identity
                .relative_package_path()
                .cmp(&right.identity.relative_package_path())
        })
}

fn posture_rank(posture: &SkillRecommendationPosture) -> u8 {
    match posture {
        SkillRecommendationPosture::Recommended => 0,
        SkillRecommendationPosture::AlreadyActive => 1,
        SkillRecommendationPosture::SetupNeeded => 2,
        SkillRecommendationPosture::Blocked | SkillRecommendationPosture::Unknown(_) => 3,
    }
}

fn source_rank(source_kind: &zen_agent_domain::SkillPackageSourceKind) -> u8 {
    match source_kind {
        zen_agent_domain::SkillPackageSourceKind::Workspace => 0,
        zen_agent_domain::SkillPackageSourceKind::Profile => 1,
        zen_agent_domain::SkillPackageSourceKind::Static => 2,
    }
}

fn omitted_counts_for(
    omitted_entries: &[&SkillRecommendationEntrySnapshot],
) -> SkillRecommendationOmittedCounts {
    let mut counts = SkillRecommendationOmittedCounts::default();
    for entry in omitted_entries {
        match entry.posture() {
            SkillRecommendationPosture::Recommended => counts.recommended += 1,
            SkillRecommendationPosture::AlreadyActive => counts.already_active += 1,
            SkillRecommendationPosture::SetupNeeded => counts.setup_needed += 1,
            SkillRecommendationPosture::Blocked | SkillRecommendationPosture::Unknown(_) => {
                counts.blocked += 1;
            }
        }
    }
    counts
}

fn entry_summary(
    posture: &SkillRecommendationPosture,
    text_score: &SkillRecommendationTextScore,
    first_reason: Option<&SkillReasonCode>,
) -> String {
    let match_label = if text_score.relevance_score == 0 {
        "semantic similarity"
    } else if text_score.name_matched {
        "name"
    } else if text_score.matched_tags > 0 {
        "tag"
    } else if text_score.category_matched {
        "category"
    } else {
        "description"
    };
    match posture {
        SkillRecommendationPosture::Recommended => {
            format!("Recommended skill matched by {match_label}.")
        }
        SkillRecommendationPosture::AlreadyActive => {
            format!("Already active skill matched by {match_label}.")
        }
        SkillRecommendationPosture::SetupNeeded => {
            "Matched skill needs setup before use.".to_owned()
        }
        SkillRecommendationPosture::Blocked | SkillRecommendationPosture::Unknown(_) => {
            let reason = first_reason
                .map(SkillReasonCode::as_str)
                .unwrap_or("skill.catalog.blocked");
            format!("Matched skill is blocked: {reason}.")
        }
    }
}

fn recommendation_summary(
    entries: &[SkillRecommendationEntrySnapshot],
    matched_count: u32,
) -> String {
    let recommended = entries
        .iter()
        .filter(|entry| entry.posture() == &SkillRecommendationPosture::Recommended)
        .count();
    let active = entries
        .iter()
        .filter(|entry| entry.posture() == &SkillRecommendationPosture::AlreadyActive)
        .count();
    let setup = entries
        .iter()
        .filter(|entry| entry.posture() == &SkillRecommendationPosture::SetupNeeded)
        .count();
    let blocked = entries
        .iter()
        .filter(|entry| entry.posture() == &SkillRecommendationPosture::Blocked)
        .count();
    format!(
        "Returned {} of {matched_count} matched skills: {recommended} recommended, {active} already active, {setup} setup needed, {blocked} blocked.",
        entries.len()
    )
}

fn normalize_skill_name(name: &str) -> String {
    name.trim().to_lowercase()
}

fn push_unique(reason_codes: &mut Vec<SkillReasonCode>, reason_code: SkillReasonCode) {
    if !reason_codes.contains(&reason_code) {
        reason_codes.push(reason_code);
    }
}
