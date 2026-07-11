use zen_agent_app::{
    validate_recommend_skills_request, RecommendSkillsRequest, SkillRecommendationValidationError,
};

#[test]
fn recommendation_request_applies_defaults_and_deduplicates_active_names() {
    let request = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "  Review the Rust API design  ".to_owned(),
        session_id: Some("session-1".to_owned()),
        active_skill_names: vec![
            "rust-review".to_owned(),
            "rust-review".to_owned(),
            "docs".to_owned(),
        ],
        limit: 0,
    })
    .unwrap();

    assert_eq!(request.prompt_preview(), "Review the Rust API design");
    assert_eq!(request.limit(), 5);
    assert_eq!(request.active_skill_names(), ["docs", "rust-review"]);
}

#[test]
fn recommendation_request_rejects_empty_oversized_and_invalid_limit() {
    let empty = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "   ".to_owned(),
        session_id: None,
        active_skill_names: vec![],
        limit: 5,
    });
    assert_eq!(empty, Err(SkillRecommendationValidationError::EmptyPrompt));

    let oversized = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "界".repeat(1366),
        session_id: None,
        active_skill_names: vec![],
        limit: 5,
    });
    assert_eq!(
        oversized,
        Err(SkillRecommendationValidationError::PromptTooLarge {
            actual_bytes: 4098,
            maximum_bytes: 4096,
        })
    );

    let invalid_limit = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "review".to_owned(),
        session_id: None,
        active_skill_names: vec![],
        limit: 21,
    });
    assert_eq!(
        invalid_limit,
        Err(SkillRecommendationValidationError::InvalidLimit {
            actual: 21,
            minimum: 1,
            maximum: 20,
        })
    );
}
use zen_agent_app::score_skill_recommendation_text;

#[test]
fn recommendation_text_matching_is_case_and_punctuation_stable() {
    let score = score_skill_recommendation_text(
        "RUST, api-review!",
        "rust-api-review",
        "Rust API Review",
        "engineering",
        &["rust".to_owned(), "api-review".to_owned()],
        "Review public API compatibility and Rust design.",
    );
    assert!(score.name_matched);
    assert_eq!(score.matched_tags, 2);
    assert_eq!(score.relevance_score, 85);
}

#[test]
fn recommendation_text_matching_supports_chinese_substrings() {
    let score = score_skill_recommendation_text(
        "请帮我审查接口设计",
        "api-review",
        "审查接口",
        "工程",
        &["接口".to_owned(), "审查".to_owned()],
        "审查接口兼容性和错误处理",
    );
    assert!(score.name_matched);
    assert_eq!(score.matched_tags, 2);
    assert_eq!(score.matched_description_terms, 0);
    assert_eq!(score.relevance_score, 70);
}
