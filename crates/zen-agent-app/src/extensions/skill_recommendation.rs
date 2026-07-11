use std::collections::BTreeSet;

pub const DEFAULT_SKILL_RECOMMENDATION_LIMIT: u32 = 5;
pub const MAX_SKILL_RECOMMENDATION_LIMIT: u32 = 20;
pub const MAX_SKILL_RECOMMENDATION_PROMPT_BYTES: usize = 4096;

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
}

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
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(ValidatedRecommendSkillsRequest {
        prompt_preview,
        session_id: request.session_id,
        active_skill_names,
        limit,
    })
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
        .filter(|tag| field_matches_terms_or_compact(tag, &terms, &compact_query))
        .count() as u32;
    let category_matched = field_matches_terms_or_compact(category, &terms, &compact_query);
    let description_terms = normalize_text(description)
        .split_whitespace()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let matched_description_terms = terms
        .iter()
        .filter(|term| description_terms.contains(*term))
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

fn value_matches_query(value: &str, normalized_query: &str, compact_query: &str) -> bool {
    let normalized_value = normalize_text(value);
    if normalized_value.is_empty() {
        return false;
    }
    normalized_value == normalized_query
        || (contains_non_ascii(value) && compact_query.contains(&compact_text(value)))
}

fn field_matches_terms_or_compact(
    value: &str,
    query_terms: &BTreeSet<String>,
    compact_query: &str,
) -> bool {
    let normalized_value = normalize_text(value);
    if normalized_value.is_empty() {
        return false;
    }
    query_terms.contains(&normalized_value) || compact_query.contains(&compact_text(value))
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

fn query_terms(prompt_preview: &str) -> BTreeSet<String> {
    normalize_text(prompt_preview)
        .split_whitespace()
        .map(str::to_owned)
        .filter(|term| !term.is_empty())
        .collect()
}

fn contains_non_ascii(value: &str) -> bool {
    !value.is_ascii()
}
