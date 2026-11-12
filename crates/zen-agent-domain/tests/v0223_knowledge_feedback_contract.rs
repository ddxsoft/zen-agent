use anyhow::Result;
use serde_json::json;
use zen_agent_domain::*;

fn input() -> serde_json::Value {
    json!({"request_id":uuid::Uuid::new_v4().to_string(),"search_id":"search_a","source_id":"guide","content_version":"digest_v1","label":"incorrect"})
}
#[test]
fn feedback_wire_rejects_origin_scope_eval_and_free_text_fields() -> Result<()> {
    for field in [
        "origin",
        "workspace_id",
        "session_id",
        "user",
        "eval",
        "note",
        "query",
        "body",
    ] {
        let mut value = input();
        value[field] = json!("private");
        assert!(serde_json::from_value::<KnowledgeFeedbackInput>(value).is_err());
    }
    let mut value = input();
    value["label"] = json!("correct");
    assert!(serde_json::from_value::<KnowledgeFeedbackInput>(value).is_err());
    Ok(())
}
#[test]
fn correctness_requires_explicit_known_source_version_but_usefulness_can_scope_search() -> Result<()>
{
    for label in ["incorrect", "outdated"] {
        let mut value = input();
        value["label"] = json!(label);
        value["content_version"] = json!(null);
        assert!(serde_json::from_value::<KnowledgeFeedbackInput>(value)?
            .validate()
            .is_err());
    }
    for label in ["useful", "not-useful"] {
        let value = json!({"request_id":uuid::Uuid::new_v4().to_string(),"search_id":"search_a","label":label});
        serde_json::from_value::<KnowledgeFeedbackInput>(value)?.validate()?;
    }
    Ok(())
}
#[test]
fn ids_versions_and_windows_have_explicit_bounds_and_no_path_payloads() -> Result<()> {
    for field in ["search_id", "source_id", "content_version"] {
        for invalid in [
            "".to_string(),
            "x".repeat(129),
            "E:/private/file.md".to_string(),
            "private query text".to_string(),
        ] {
            let mut value = input();
            value[field] = json!(invalid);
            assert!(serde_json::from_value::<KnowledgeFeedbackInput>(value)?
                .validate()
                .is_err());
        }
    }
    let mut value = input();
    value["request_id"] = json!("not_a_uuid");
    assert!(serde_json::from_value::<KnowledgeFeedbackInput>(value)?
        .validate()
        .is_err());
    for days in [1, 7, 30] {
        KnowledgeUsageQuery {
            workspace_id: "workspace_a".into(),
            days,
        }
        .validate()?;
    }
    for days in [0, 31] {
        assert!(KnowledgeUsageQuery {
            workspace_id: "workspace_a".into(),
            days
        }
        .validate()
        .is_err());
    }
    Ok(())
}
#[test]
fn reason_codes_are_known_enums_not_arbitrary_private_diagnostics() -> Result<()> {
    for valid in [
        "knowledge.search.zero_match",
        "knowledge.backend.failed",
        "knowledge.resource_changed",
        "retrieval.content_blocked",
    ] {
        validate_knowledge_feedback_reason(valid)?;
    }
    for invalid in [
        "private error detail",
        "knowledge.fake_secret",
        "knowledge.backend.failed: C:/secret",
    ] {
        assert!(validate_knowledge_feedback_reason(invalid).is_err());
    }
    Ok(())
}

#[test]
fn chinese_workspace_identity_remains_compatible_with_existing_retrieval_scope() -> Result<()> {
    let owner = RetrievalOwner {
        user_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        workspace_id: "中文工作区".into(),
        session_id: SessionId(uuid::Uuid::new_v4()),
        task_id: "task_a".into(),
        turn_id: "turn_a".into(),
        authorization_digest: "auth_a".into(),
    };
    validate_knowledge_feedback_owner(&owner)?;
    KnowledgeUsageQuery {
        workspace_id: owner.workspace_id,
        days: 7,
    }
    .validate()?;
    Ok(())
}
