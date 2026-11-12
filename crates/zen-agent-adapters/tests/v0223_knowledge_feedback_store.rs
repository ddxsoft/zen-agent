use anyhow::Result;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
#[path = "support/v0223_feedback_retention.rs"]
mod retention_tests;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::KnowledgeFeedbackStorePort;

fn owner(workspace: &str) -> RetrievalOwner {
    RetrievalOwner {
        user_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        workspace_id: workspace.into(),
        session_id: SessionId(Uuid::new_v4()),
        task_id: "task_a".into(),
        turn_id: "turn_a".into(),
        authorization_digest: "auth_a".into(),
    }
}
fn event(owner: &RetrievalOwner, search: &str, kind: KnowledgeUseKind) -> KnowledgeUseEvent {
    let source = kind != KnowledgeUseKind::SearchCompleted;
    KnowledgeUseEvent {
        event_id: Uuid::new_v4().to_string(),
        workspace_id: owner.workspace_id.clone(),
        session_id: owner.session_id.0.to_string(),
        task_id: owner.task_id.clone(),
        turn_id: owner.turn_id.clone(),
        authorization_digest: owner.authorization_digest.clone(),
        search_id: search.into(),
        source_id: source.then(|| "source_a".into()),
        content_version: source.then(|| "digest_v1".into()),
        policy_revision: "policy_1".into(),
        tool_call_id: format!("{kind:?}_call"),
        model_request_id: matches!(
            kind,
            KnowledgeUseKind::ConsumedByModel | KnowledgeUseKind::CitedInFinal
        )
        .then(|| "request_1".into()),
        completion_event_id: (kind == KnowledgeUseKind::CitedInFinal)
            .then(|| "completion_1".into()),
        result_count: (kind == KnowledgeUseKind::SearchCompleted).then_some(1),
        reason_code: (kind == KnowledgeUseKind::FetchFailed)
            .then(|| "knowledge.resource_changed".into()),
        kind,
        recorded_at: OffsetDateTime::now_utc(),
    }
}
fn feedback(search: &str, label: KnowledgeFeedbackLabel) -> KnowledgeFeedbackInput {
    KnowledgeFeedbackInput {
        request_id: Uuid::new_v4().to_string(),
        search_id: search.into(),
        source_id: Some("source_a".into()),
        content_version: Some("digest_v1".into()),
        label,
    }
}
async fn prepared() -> Result<(SqliteRuntimeStateStore, RetrievalOwner)> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let scope = owner("workspace_a");
    store
        .record_use(&event(
            &scope,
            "search_a",
            KnowledgeUseKind::SearchCompleted,
        ))
        .await?;
    store
        .record_use(&event(&scope, "search_a", KnowledgeUseKind::FetchSucceeded))
        .await?;
    Ok((store, scope))
}
async fn report(store: &SqliteRuntimeStateStore, workspace: &str) -> Result<KnowledgeUsageReport> {
    store
        .usage(&KnowledgeUsageQuery {
            workspace_id: workspace.into(),
            days: 7,
        })
        .await
}

#[tokio::test]
async fn trusted_user_lookup_restores_original_turn_only_for_retained_same_session_search(
) -> Result<()> {
    let (store, scope) = prepared().await?;
    assert_eq!(
        store
            .retained_search_owner(&scope.session_id, "search_a")
            .await?,
        scope
    );
    assert!(store
        .retained_search_owner(&SessionId(Uuid::new_v4()), "search_a")
        .await
        .is_err());
    assert!(store
        .retained_search_owner(&scope.session_id, "missing")
        .await
        .is_err());
    let mut old = event(&scope, "old_search", KnowledgeUseKind::SearchCompleted);
    old.tool_call_id = "old_search_call".into();
    old.recorded_at -= time::Duration::days(8);
    store.record_use(&old).await?;
    store.set_retention_days(7).await?;
    assert!(store
        .retained_search_owner(&scope.session_id, "old_search")
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn duplicate_model_request_and_completion_count_once_without_becoming_user_truth(
) -> Result<()> {
    let (store, scope) = prepared().await?;
    for kind in [
        KnowledgeUseKind::ConsumedByModel,
        KnowledgeUseKind::CitedInFinal,
    ] {
        for _ in 0..2 {
            store.record_use(&event(&scope, "search_a", kind)).await?;
        }
    }
    store
        .record_feedback(
            &scope,
            KnowledgeFeedbackOrigin::AgentObservation,
            &feedback("search_a", KnowledgeFeedbackLabel::Incorrect),
        )
        .await?;
    let r = report(&store, "workspace_a").await?;
    assert_eq!((r.searches, r.fetched, r.consumed, r.cited), (1, 1, 1, 1));
    assert_eq!((r.agent_observations, r.user_incorrect), (1, 0));
    Ok(())
}

#[tokio::test]
async fn feedback_owner_and_source_binding_cannot_be_forged() -> Result<()> {
    let (store, scope) = prepared().await?;
    let input = feedback("search_a", KnowledgeFeedbackLabel::Incorrect);
    for axis in 0..5 {
        let mut forged = scope.clone();
        match axis {
            0 => forged.workspace_id = "other".into(),
            1 => forged.session_id = SessionId(Uuid::new_v4()),
            2 => forged.task_id = "other".into(),
            3 => forged.turn_id = "other".into(),
            _ => forged.authorization_digest = "other".into(),
        }
        assert!(store
            .record_feedback(&forged, KnowledgeFeedbackOrigin::UserFeedback, &input)
            .await
            .is_err());
    }
    for (source, version) in [("forged", "digest_v1"), ("source_a", "digest_v2")] {
        let mut forged = input.clone();
        forged.source_id = Some(source.into());
        forged.content_version = Some(version.into());
        assert!(store
            .record_feedback(&scope, KnowledgeFeedbackOrigin::UserFeedback, &forged)
            .await
            .is_err());
    }
    assert_eq!(report(&store, "other").await?.sample_count, 0);
    assert_eq!(report(&store, "workspace_a").await?.user_incorrect, 0);
    Ok(())
}

#[tokio::test]
async fn old_version_labels_stay_old_and_unknown_version_rejects_correctness() -> Result<()> {
    let (store, scope) = prepared().await?;
    store
        .record_feedback(
            &scope,
            KnowledgeFeedbackOrigin::UserFeedback,
            &feedback("search_a", KnowledgeFeedbackLabel::Outdated),
        )
        .await?;
    let mut newer = event(&scope, "search_a", KnowledgeUseKind::FetchSucceeded);
    newer.content_version = Some("digest_v2".into());
    newer.tool_call_id = "fetch_v2".into();
    store.record_use(&newer).await?;
    newer.content_version = None;
    newer.event_id = Uuid::new_v4().to_string();
    newer.tool_call_id = "fetch_unknown".into();
    store.record_use(&newer).await?;
    let mut unknown = feedback("search_a", KnowledgeFeedbackLabel::Incorrect);
    unknown.content_version = None;
    assert!(store
        .record_feedback(&scope, KnowledgeFeedbackOrigin::UserFeedback, &unknown)
        .await
        .is_err());
    let r = report(&store, "workspace_a").await?;
    assert_eq!(
        r.sources
            .iter()
            .find(|s| s.content_version.as_deref() == Some("digest_v1"))
            .unwrap()
            .user_outdated,
        1
    );
    assert_eq!(
        r.sources
            .iter()
            .find(|s| s.content_version.as_deref() == Some("digest_v2"))
            .unwrap()
            .user_outdated,
        0
    );
    assert!(r.sources.iter().any(|s| s.content_version.is_none()));
    Ok(())
}

#[tokio::test]
async fn request_id_retries_are_idempotent_conflicts_are_explicit_and_origins_separate(
) -> Result<()> {
    let (store, scope) = prepared().await?;
    let input = feedback("search_a", KnowledgeFeedbackLabel::Incorrect);
    let first = store
        .record_feedback(&scope, KnowledgeFeedbackOrigin::UserFeedback, &input)
        .await?;
    assert!(first.stored);
    assert_eq!(
        store
            .record_feedback(&scope, KnowledgeFeedbackOrigin::UserFeedback, &input)
            .await?,
        first
    );
    let mut changed = input.clone();
    changed.label = KnowledgeFeedbackLabel::Outdated;
    assert_eq!(
        store
            .record_feedback(&scope, KnowledgeFeedbackOrigin::UserFeedback, &changed)
            .await
            .unwrap_err()
            .to_string(),
        "knowledge.feedback_request_conflict"
    );
    assert_eq!(
        store
            .record_feedback(&scope, KnowledgeFeedbackOrigin::AgentObservation, &input)
            .await
            .unwrap_err()
            .to_string(),
        "knowledge.feedback_request_conflict"
    );
    assert_eq!(report(&store, "workspace_a").await?.user_incorrect, 1);
    Ok(())
}

#[tokio::test]
async fn no_result_and_failure_denominators_do_not_mix_with_source_use() -> Result<()> {
    let (store, scope) = prepared().await?;
    let mut zero = event(&scope, "search_zero", KnowledgeUseKind::SearchCompleted);
    zero.tool_call_id = "zero_call".into();
    zero.result_count = Some(0);
    zero.reason_code = Some("knowledge.search.zero_match".into());
    store.record_use(&zero).await?;
    let mut failed = zero.clone();
    failed.event_id = Uuid::new_v4().to_string();
    failed.search_id = "search_failed".into();
    failed.tool_call_id = "failed_call".into();
    failed.reason_code = Some("knowledge.backend.failed".into());
    store.record_use(&failed).await?;
    let mut fetch_failed = event(&scope, "search_a", KnowledgeUseKind::FetchFailed);
    fetch_failed.content_version = None;
    store.record_use(&fetch_failed).await?;
    let r = report(&store, "workspace_a").await?;
    assert_eq!(
        (
            r.searches,
            r.no_results,
            r.search_failed,
            r.fetched,
            r.fetch_failed
        ),
        (3, 1, 1, 1, 1)
    );
    let mut useful = feedback("search_zero", KnowledgeFeedbackLabel::Useful);
    useful.source_id = None;
    useful.content_version = None;
    store
        .record_feedback(&scope, KnowledgeFeedbackOrigin::UserFeedback, &useful)
        .await?;
    Ok(())
}

#[tokio::test]
async fn consuming_requires_verified_fetch_and_citing_requires_that_successful_request(
) -> Result<()> {
    let (store, scope) = prepared().await?;
    let mut use_event = event(&scope, "search_a", KnowledgeUseKind::ConsumedByModel);
    use_event.content_version = Some("forged".into());
    assert!(store.record_use(&use_event).await.is_err());
    let mut cite = event(&scope, "search_a", KnowledgeUseKind::CitedInFinal);
    assert!(store.record_use(&cite).await.is_err());
    use_event.content_version = Some("digest_v1".into());
    store.record_use(&use_event).await?;
    cite.model_request_id = Some("another_request".into());
    assert!(store.record_use(&cite).await.is_err());
    cite.model_request_id = Some("request_1".into());
    store.record_use(&cite).await?;
    Ok(())
}

#[tokio::test]
async fn feedback_schema_is_metadata_only_and_additive() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("feedback.sqlite").display());
    let _store = SqliteRuntimeStateStore::connect(&url).await?;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type='table' AND name IN ('knowledge_search_runs','knowledge_source_bindings','knowledge_use_events','knowledge_feedback','knowledge_feedback_retention') ORDER BY name").fetch_all(&raw).await?;
    assert_eq!(names.len(), 5, "all five scoped feedback tables must exist");
    for table in names {
        for column in sqlx::query(&format!("PRAGMA table_info({table})"))
            .fetch_all(&raw)
            .await?
        {
            let name: String = column.try_get("name")?;
            assert!(!["query", "body", "path", "note", "prompt", "payload_json"]
                .contains(&name.as_str()));
        }
    }
    Ok(())
}

#[tokio::test]
async fn changed_policy_or_event_payload_cannot_be_replayed_as_the_original_event() -> Result<()> {
    let (store, scope) = prepared().await?;
    let mut wrong = event(&scope, "search_a", KnowledgeUseKind::FetchSucceeded);
    wrong.policy_revision = "policy_2".into();
    wrong.tool_call_id = "policy_changed_call".into();
    assert_eq!(
        store.record_use(&wrong).await.unwrap_err().to_string(),
        "knowledge.feedback_policy_changed"
    );
    let original = event(&scope, "search_a", KnowledgeUseKind::ConsumedByModel);
    store.record_use(&original).await?;
    let mut reused_id = original.clone();
    reused_id.model_request_id = Some("another_request".into());
    assert_eq!(
        store.record_use(&reused_id).await.unwrap_err().to_string(),
        "knowledge.feedback_event_conflict"
    );
    let mut changed_search = event(&scope, "search_a", KnowledgeUseKind::SearchCompleted);
    changed_search.result_count = Some(0);
    assert_eq!(
        store
            .record_use(&changed_search)
            .await
            .unwrap_err()
            .to_string(),
        "knowledge.feedback_event_conflict"
    );
    Ok(())
}

#[tokio::test]
async fn event_id_collision_cannot_hide_behind_a_separate_semantic_duplicate() -> Result<()> {
    let (store, scope) = prepared().await?;
    let first = event(&scope, "search_a", KnowledgeUseKind::ConsumedByModel);
    store.record_use(&first).await?;
    let mut second = first.clone();
    second.event_id = Uuid::new_v4().to_string();
    second.model_request_id = Some("second_request".into());
    store.record_use(&second).await?;
    let mut collision = first;
    collision.event_id = second.event_id;
    assert_eq!(
        store.record_use(&collision).await.unwrap_err().to_string(),
        "knowledge.feedback_event_conflict"
    );
    Ok(())
}

#[tokio::test]
async fn chinese_workspace_statistics_and_drop_counter_are_isolated() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let scope = owner("研发工作区");
    store
        .record_use(&event(
            &scope,
            "search_a",
            KnowledgeUseKind::SearchCompleted,
        ))
        .await?;
    store.note_dropped(&scope.workspace_id).await?;
    let r = report(&store, &scope.workspace_id).await?;
    assert_eq!((r.searches, r.dropped_count), (1, 1));
    let r = report(&store, "其他工作区").await?;
    assert_eq!((r.searches, r.dropped_count), (0, 0));
    Ok(())
}
