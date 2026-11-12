#[path = "support/v0221_knowledge.rs"]
mod support;
#[path = "../src/knowledge/feedback/tracking.rs"]
mod tracking;
use anyhow::Result;
use std::sync::Arc;
use time::OffsetDateTime;
use tracking::KnowledgeUseTracker;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::*;
#[path = "support/v0223_tracking_faults.rs"]
mod faults;
#[path = "support/v0223_tracking_runtime.rs"]
mod runtime_support;

#[tokio::test]
async fn actual_runtime_chain_records_fetch_consumption_and_persisted_final_citation() -> Result<()>
{
    let (_files, app, store, _tracker, model) =
        runtime_support::runtime(true, false, false).await?;
    let session = app.session().start_session().await?;
    let result = app
        .session()
        .submit_prompt(session.session_id.clone(), "按知识库回答".into())
        .await?;
    assert!(result.assistant_text.contains("[source: "));
    assert_eq!(model.state.lock().unwrap().2.len(), 3);
    let r = store
        .usage(&KnowledgeUsageQuery {
            workspace_id: session.workspace_id,
            days: 7,
        })
        .await?;
    assert_eq!((r.searches, r.fetched, r.consumed, r.cited), (1, 1, 1, 1));
    let events = store
        .list_session_events(&SessionId(uuid::Uuid::parse_str(&session.session_id)?))
        .await?;
    let completed = events
        .iter()
        .find(|e| e.event_kind == RuntimeEventKind::AssistantTurnCompleted)
        .unwrap();
    let raw = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        _files.temp.path().join("tracking.sqlite").display()
    ))
    .await?;
    let citation: String = sqlx::query_scalar(
        "SELECT completion_event_id FROM knowledge_use_events WHERE kind='CitedInFinal'",
    )
    .fetch_one(&raw)
    .await?;
    assert_eq!(citation, completed.event_id.0.to_string());
    Ok(())
}

fn owner() -> RetrievalOwner {
    tracking::owner_from_parts(
        zen_agent_domain::UserId::local_single_user(),
        None,
        "workspace_a",
        &uuid::Uuid::new_v4().to_string(),
        "task_a",
        "turn_a",
        &std::env::temp_dir(),
    )
    .unwrap()
}
async fn usage(
    store: &SqliteRuntimeStateStore,
    owner: &RetrievalOwner,
) -> Result<KnowledgeUsageReport> {
    store
        .usage(&KnowledgeUsageQuery {
            workspace_id: owner.workspace_id.clone(),
            days: 7,
        })
        .await
}
async fn evidence() -> Result<(
    support::RetrievalFixture,
    String,
    KnowledgeReference,
    String,
)> {
    let f = support::RetrievalFixture::filesystem().await?;
    let value = f
        .harness
        .search_projected(
            &f.a,
            r#"{"query":"知识库","backend_ids":["docs"]}"#,
            support::RetrievalFixture::deadline(),
            &tokio_util::sync::CancellationToken::new(),
            OffsetDateTime::now_utc(),
        )
        .await?;
    let handle = value["hits"][0]["reference_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reference = f.harness.references().resolve(
        &zen_agent_app::retrieval_test_support::RetrievalScope::from_context(&f.a)?,
        &handle,
        OffsetDateTime::now_utc(),
    )?;
    let fetched = f
        .harness
        .fetch(
            &f.a,
            &serde_json::json!({"reference_id":handle}).to_string(),
            support::RetrievalFixture::deadline(),
            OffsetDateTime::now_utc(),
        )
        .await?;
    Ok((f, handle, reference, fetched.to_string()))
}

#[tokio::test]
async fn search_zero_and_failure_are_separate_and_default_tracking_is_off() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let tracker = KnowledgeUseTracker::new(Arc::new(store.clone()));
    let owner = owner();
    assert!(tracker
        .search_completed(&owner, "off", 0, None)
        .await
        .is_err());
    assert_eq!(usage(&store, &owner).await?.searches, 0);
    tracker.set_enabled(true).await;
    let a = tracker
        .search_completed(&owner, "empty", 0, Some("knowledge.search.zero_match"))
        .await?;
    let b = tracker
        .search_completed(&owner, "failed", 0, Some("knowledge.timeout"))
        .await?;
    assert_ne!(a, b);
    let r = usage(&store, &owner).await?;
    assert_eq!((r.searches, r.no_results, r.search_failed), (2, 1, 1));
    Ok(())
}

#[tokio::test]
async fn only_the_exact_delivered_fetch_in_a_successful_request_is_consumed() -> Result<()> {
    let (_files, handle, reference, output) = evidence().await?;
    let db_path = _files.temp.path().join("receipt.sqlite");
    let url = format!("sqlite://{}?mode=rwc", db_path.display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let tracker = KnowledgeUseTracker::new(Arc::new(store.clone()));
    tracker.set_enabled(true).await;
    let owner = owner();
    let search = tracker.search_completed(&owner, "search", 1, None).await?;
    tracker.bind_reference(
        &owner,
        &search,
        &handle,
        &reference,
        "knowledge-policy-v1",
        OffsetDateTime::now_utc(),
    )?;
    tracker
        .fetched(&owner, &search, &reference, "fetch", true, None)
        .await?;
    assert_eq!(usage(&store, &owner).await?.consumed, 0);
    tracker.delivered(&owner, &handle, "old-fetch", &output)?;
    tracker.delivered(&owner, &handle, "provider-fetch", &output)?;
    let request = ChatCompletionRequest {
        messages: vec![ModelMessage::tool(
            "provider-fetch",
            Some("knowledge.fetch".into()),
            output.clone(),
        )],
        tools: vec![],
    };
    let selected = tracker.references_in_request(&owner, &request);
    assert_eq!(selected, vec![(handle.clone(), "provider-fetch".into())]);
    let mut trimmed = request.clone();
    trimmed.messages[0].content = "removed by guard".into();
    assert!(tracker.references_in_request(&owner, &trimmed).is_empty());
    let mut plain = request.clone();
    plain.messages[0] = ModelMessage::user(output);
    assert!(tracker.references_in_request(&owner, &plain).is_empty());
    let mut other = owner.clone();
    other.turn_id = "other_turn".into();
    assert!(tracker.references_in_request(&other, &request).is_empty());
    // A failed attempt never calls consumed; the successful retry is distinct.
    assert_eq!(usage(&store, &owner).await?.consumed, 0);
    tracker
        .consumed_receipts(&owner, "successful-request", &selected)
        .await?;
    tracker
        .consumed_receipts(&owner, "successful-request", &selected)
        .await?;
    assert_eq!(usage(&store, &owner).await?.consumed, 1);
    let raw = sqlx::SqlitePool::connect(&url).await?;
    let consumed_tool: String = sqlx::query_scalar(
        "SELECT tool_call_id FROM knowledge_use_events WHERE kind='ConsumedByModel'",
    )
    .fetch_one(&raw)
    .await?;
    assert_eq!(consumed_tool, "provider-fetch");
    tracker
        .cited_in_answer(&owner, "completion-1", &format!("plain {handle}"))
        .await?;
    assert_eq!(usage(&store, &owner).await?.cited, 0);
    tracker
        .cited_in_answer(
            &owner,
            "completion-1",
            &format!("已核对 [source: {handle}]。"),
        )
        .await?;
    tracker
        .cited_in_answer(
            &owner,
            "completion-1",
            &format!("已核对 [source: {handle}]。"),
        )
        .await?;
    assert_eq!(usage(&store, &owner).await?.cited, 1);
    tracker
        .cited_in_answer(
            &owner,
            "completion-uri",
            &format!(
                "依据 [source: {}]。",
                reference.uri.as_ref().unwrap().as_str()
            ),
        )
        .await?;
    assert_eq!(usage(&store, &owner).await?.cited, 2);
    let cited_tool: String = sqlx::query_scalar(
        "SELECT tool_call_id FROM knowledge_use_events WHERE kind='CitedInFinal' LIMIT 1",
    )
    .fetch_one(&raw)
    .await?;
    assert_eq!(cited_tool, "provider-fetch");
    tracker.delivered(&owner, &handle, "third-fetch", "third")?;
    tracker.delivered(&owner, &handle, "fourth-fetch", "fourth")?;
    assert!(tracker
        .delivered(&owner, &handle, "fifth-fetch", "fifth")
        .is_err());
    assert_eq!(tracker.diagnostics().dropped, 1);
    Ok(())
}

#[tokio::test]
async fn another_search_and_unconsumed_or_quoted_handles_do_not_become_citations() -> Result<()> {
    let (_files, handle, reference, output) = evidence().await?;
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let tracker = KnowledgeUseTracker::new(Arc::new(store.clone()));
    tracker.set_enabled(true).await;
    let owner = owner();
    let first = tracker.search_completed(&owner, "first", 1, None).await?;
    let second = tracker.search_completed(&owner, "second", 1, None).await?;
    tracker.bind_reference(
        &owner,
        &first,
        &handle,
        &reference,
        "knowledge-policy-v1",
        OffsetDateTime::now_utc(),
    )?;
    tracker
        .fetched(&owner, &first, &reference, "fetch", true, None)
        .await?;
    tracker.delivered(&owner, &handle, "fetch", &output)?;
    tracker
        .cited_in_answer(&owner, "before-consume", &format!("[source: {handle}]"))
        .await?;
    assert_eq!(usage(&store, &owner).await?.cited, 0);
    tracker
        .consumed(&owner, "success", &[handle.clone()])
        .await?;
    for text in [
        format!("``[source: {handle}]``"),
        format!("````text\n~~~\n[source: {handle}]\n````"),
        format!("`[source: {handle}]`"),
        format!("```text\n[source: {handle}]\n```"),
        format!("\\[source: {handle}]"),
        format!("    [source: {handle}]"),
        format!("\t[source: {handle}]"),
        format!("`example\n[source: {handle}]\nend`"),
        format!("> [source: {handle}]"),
        "[source: unknown-handle]".into(),
    ] {
        tracker.cited_in_answer(&owner, "quoted", &text).await?;
    }
    assert_eq!(usage(&store, &owner).await?.cited, 0);
    let input = KnowledgeFeedbackInput {
        request_id: uuid::Uuid::new_v4().to_string(),
        search_id: second,
        source_id: Some(reference.source_id.as_str().into()),
        content_version: reference.content_digest.as_ref().map(|v| v.as_str().into()),
        label: KnowledgeFeedbackLabel::Incorrect,
    };
    assert!(store
        .record_feedback(&owner, KnowledgeFeedbackOrigin::UserFeedback, &input)
        .await
        .is_err());
    assert_eq!(
        (
            usage(&store, &owner).await?.searches,
            usage(&store, &owner).await?.consumed
        ),
        (2, 1)
    );
    Ok(())
}

#[tokio::test]
async fn metadata_is_bounded_per_session_globally_and_by_fixed_ttl() -> Result<()> {
    let (_files, _, reference, _) = evidence().await?;
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let tracker = KnowledgeUseTracker::new(Arc::new(store));
    tracker.set_enabled(true).await;
    let scope = owner();
    let now = OffsetDateTime::now_utc();
    for n in 0..128 {
        let mut turn = scope.clone();
        turn.turn_id = format!("turn_{n}");
        tracker.bind_reference(
            &turn,
            "search",
            &format!("ref_{n}"),
            &reference,
            "policy",
            now,
        )?;
    }
    assert!(tracker
        .bind_reference(&scope, "search", "overflow", &reference, "policy", now)
        .is_err());
    assert_eq!(tracker.diagnostics().references, 128);
    for n in 128..2300 {
        let mut other = scope.clone();
        other.session_id = SessionId(uuid::Uuid::new_v4());
        let _ = tracker.bind_reference(
            &other,
            "search",
            &format!("ref_{n}"),
            &reference,
            "policy",
            now,
        );
    }
    let d = tracker.diagnostics();
    assert!(d.references <= 2048);
    assert!(d.retained_bytes <= 8 * 1024 * 1024);
    assert!(d.dropped > 0);
    tracker.set_enabled(false).await;
    assert_eq!(tracker.diagnostics().references, 0);
    tracker.set_enabled(true).await;
    tracker.bind_reference(
        &scope,
        "search",
        "expired",
        &reference,
        "policy",
        now - time::Duration::minutes(16),
    )?;
    assert!(tracker.search_for_reference(&scope, "expired").is_none());
    assert_eq!(tracker.diagnostics().references, 0);
    Ok(())
}

#[tokio::test]
async fn streaming_success_is_consumed_and_answer_without_citation_is_not_cited() -> Result<()> {
    for (streaming, citation) in [(true, true), (false, false)] {
        let (_files, app, store, _tracker, _model) =
            runtime_support::runtime(citation, false, streaming).await?;
        let session = app.session().start_session().await?;
        app.session()
            .submit_prompt(session.session_id, "核对指南".into())
            .await?;
        let report = store
            .usage(&KnowledgeUsageQuery {
                workspace_id: session.workspace_id,
                days: 7,
            })
            .await?;
        assert_eq!(
            (report.fetched, report.consumed, report.cited),
            (1, 1, u64::from(citation))
        );
    }
    Ok(())
}

#[tokio::test]
async fn failed_provider_response_never_counts_the_delivered_fetch_as_consumed() -> Result<()> {
    let (_files, app, store, _tracker, _model) =
        runtime_support::runtime(true, true, false).await?;
    let session = app.session().start_session().await?;
    assert!(app
        .session()
        .submit_prompt(session.session_id, "核对指南".into())
        .await
        .is_err());
    let report = store
        .usage(&KnowledgeUsageQuery {
            workspace_id: session.workspace_id,
            days: 7,
        })
        .await?;
    assert_eq!(
        (
            report.searches,
            report.fetched,
            report.consumed,
            report.cited
        ),
        (1, 1, 0, 0)
    );
    Ok(())
}
