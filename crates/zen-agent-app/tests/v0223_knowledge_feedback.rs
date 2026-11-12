#[path = "../src/knowledge/feedback/service.rs"]
mod feedback_service;
#[path = "support/v0221_knowledge.rs"]
mod support;
use anyhow::Result;
use feedback_service::KnowledgeFeedbackService;
use std::sync::Arc;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::*;

async fn fixture() -> Result<(
    SqliteRuntimeStateStore,
    RetrievalOwner,
    KnowledgeFeedbackInput,
)> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let scope = RetrievalOwner {
        user_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        workspace_id: "workspace_a".into(),
        session_id: SessionId(Uuid::new_v4()),
        task_id: "task_a".into(),
        turn_id: "turn_a".into(),
        authorization_digest: "auth_a".into(),
    };
    store
        .record_use(&use_event(&scope, "search_a", None))
        .await?;
    let mut reference = None;
    // The binding comes from a real guarded filesystem search/fetch, never a
    // fixed document body that bypasses current source digest verification.
    let f = support::RetrievalFixture::filesystem().await?;
    let found = f
        .harness
        .search(
            &f.a,
            r#"{"query":"知识库","backend_ids":["docs"]}"#,
            support::RetrievalFixture::deadline(),
        )
        .await?;
    for hit in found.hits {
        let r = hit.citation.reference;
        let id = f.harness.references().issue(
            &zen_agent_app::retrieval_test_support::RetrievalScope::from_context(&f.a)?,
            &r,
            OffsetDateTime::now_utc(),
        )?;
        f.harness
            .fetch(
                &f.a,
                &serde_json::json!({"reference_id":id}).to_string(),
                support::RetrievalFixture::deadline(),
                OffsetDateTime::now_utc(),
            )
            .await?;
        reference = Some(r);
        break;
    }
    let reference = reference.expect("real file evidence must be found");
    store
        .record_use(&use_event(&scope, "search_a", Some(&reference)))
        .await?;
    Ok((
        store,
        scope,
        KnowledgeFeedbackInput {
            request_id: Uuid::new_v4().to_string(),
            search_id: "search_a".into(),
            source_id: Some(reference.source_id.as_str().into()),
            content_version: reference.content_digest.map(|v| v.as_str().into()),
            label: KnowledgeFeedbackLabel::Incorrect,
        },
    ))
}
fn use_event(
    owner: &RetrievalOwner,
    search: &str,
    reference: Option<&KnowledgeReference>,
) -> KnowledgeUseEvent {
    KnowledgeUseEvent {
        event_id: Uuid::new_v4().to_string(),
        workspace_id: owner.workspace_id.clone(),
        session_id: owner.session_id.0.to_string(),
        task_id: owner.task_id.clone(),
        turn_id: owner.turn_id.clone(),
        authorization_digest: owner.authorization_digest.clone(),
        search_id: search.into(),
        source_id: reference.map(|r| r.source_id.as_str().into()),
        content_version: reference
            .and_then(|r| r.content_digest.as_ref().map(|v| v.as_str().into())),
        policy_revision: "policy_1".into(),
        tool_call_id: if reference.is_some() {
            "fetch"
        } else {
            "search"
        }
        .into(),
        model_request_id: None,
        completion_event_id: None,
        result_count: reference.is_none().then_some(1),
        reason_code: None,
        kind: if reference.is_some() {
            KnowledgeUseKind::FetchSucceeded
        } else {
            KnowledgeUseKind::SearchCompleted
        },
        recorded_at: OffsetDateTime::now_utc(),
    }
}

#[tokio::test]
async fn agent_entry_fixes_origin_and_local_user_entry_counts_separately() -> Result<()> {
    let (store, owner, input) = fixture().await?;
    let service = KnowledgeFeedbackService::new(Arc::new(store));
    service.set_enabled(true).await;
    service.agent_feedback(&owner, &input).await?;
    let r = service.usage(&owner, 7).await?;
    assert_eq!((r.agent_observations, r.user_incorrect), (1, 0));
    let mut user = input;
    user.request_id = Uuid::new_v4().to_string();
    service.user_feedback(&owner, &user).await?;
    let r = service.usage(&owner, 7).await?;
    assert_eq!((r.agent_observations, r.user_incorrect), (1, 1));
    Ok(())
}
#[tokio::test]
async fn default_off_and_disabled_service_retains_previously_stored_user_data() -> Result<()> {
    let (store, owner, input) = fixture().await?;
    let service = KnowledgeFeedbackService::new(Arc::new(store.clone()));
    assert_eq!(
        service
            .agent_feedback(&owner, &input)
            .await
            .unwrap_err()
            .to_string(),
        "knowledge.feedback_disabled"
    );
    service.set_enabled(true).await;
    service.user_feedback(&owner, &input).await?;
    service.set_enabled(false).await;
    let mut another = input;
    another.request_id = Uuid::new_v4().to_string();
    assert_eq!(
        service
            .user_feedback(&owner, &another)
            .await
            .unwrap_err()
            .to_string(),
        "knowledge.feedback_disabled"
    );
    assert_eq!(
        store
            .usage(&KnowledgeUsageQuery {
                workspace_id: owner.workspace_id,
                days: 7
            })
            .await?
            .user_incorrect,
        1
    );
    Ok(())
}
#[tokio::test]
async fn report_workspace_comes_from_trusted_owner_and_rejects_invalid_window() -> Result<()> {
    let (store, owner, input) = fixture().await?;
    let service = KnowledgeFeedbackService::new(Arc::new(store));
    service.set_enabled(true).await;
    service.user_feedback(&owner, &input).await?;
    let mut another = owner.clone();
    another.workspace_id = "workspace_b".into();
    assert_eq!(service.usage(&another, 7).await?.sample_count, 0);
    for days in [0, 31] {
        assert!(service.usage(&owner, days).await.is_err());
    }
    Ok(())
}

#[tokio::test]
async fn explicit_service_write_failure_is_reported_without_success_receipt() -> Result<()> {
    let (seed, owner, input) = fixture().await?;
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("feedback.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    store
        .record_use(&use_event(&owner, "search_a", None))
        .await?;
    // A search-level useful label avoids adding a synthetic source binding.
    let mut input = input;
    input.label = KnowledgeFeedbackLabel::Useful;
    input.source_id = None;
    input.content_version = None;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("CREATE TRIGGER fixture_explicit_failure BEFORE INSERT ON knowledge_feedback BEGIN SELECT RAISE(ABORT,'disk is full private database path'); END").execute(&raw).await?;
    let service = KnowledgeFeedbackService::new(Arc::new(store.clone()));
    service.set_enabled(true).await;
    assert_eq!(
        service
            .user_feedback(&owner, &input)
            .await
            .unwrap_err()
            .to_string(),
        "knowledge.feedback_store_unavailable"
    );
    assert_eq!(
        store
            .usage(&KnowledgeUsageQuery {
                workspace_id: owner.workspace_id,
                days: 7
            })
            .await?
            .user_useful,
        0
    );
    drop(seed);
    Ok(())
}
