use super::*;

#[tokio::test]
async fn failed_diagnostic_transaction_does_not_fail_real_file_retrieval() -> Result<()> {
    let (files, app, store, tracker, _model) = runtime_support::runtime(true, false, false).await?;
    let raw = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        files.temp.path().join("tracking.sqlite").display()
    ))
    .await?;
    sqlx::query("CREATE TRIGGER fixture_tracking_failure BEFORE INSERT ON knowledge_use_events BEGIN SELECT RAISE(ABORT,'fixture diagnostic failure'); END").execute(&raw).await?;
    let session = app.session().start_session().await?;
    let result = app
        .session()
        .submit_prompt(session.session_id, "核对指南".into())
        .await?;
    assert!(result.assistant_text.contains("[source: "));
    let r = store
        .usage(&KnowledgeUsageQuery {
            workspace_id: session.workspace_id,
            days: 7,
        })
        .await?;
    assert_eq!((r.searches, r.consumed, r.cited), (0, 0, 0));
    assert!(r.dropped_count > 0);
    assert!(tracker.diagnostics().dropped > 0);
    Ok(())
}

#[tokio::test]
async fn partial_stream_and_cancelled_requests_do_not_count_consumption_or_citation() -> Result<()>
{
    let (_files, app, store, _tracker, model) = runtime_support::runtime(true, false, true).await?;
    model
        .stream_failure
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let session = app.session().start_session().await?;
    let _ = app
        .session()
        .submit_prompt(session.session_id, "读取指南".into())
        .await;
    let r = store
        .usage(&KnowledgeUsageQuery {
            workspace_id: session.workspace_id,
            days: 7,
        })
        .await?;
    assert_eq!((r.fetched, r.consumed, r.cited), (1, 0, 0));
    let (_files, app, store, _tracker, model) =
        runtime_support::runtime(true, false, false).await?;
    model
        .paused
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let session = app.session().start_session().await?;
    let turn = uuid::Uuid::new_v4().to_string();
    let running = tokio::spawn({
        let app = app.clone();
        let id = session.session_id.clone();
        let turn = turn.clone();
        async move {
            app.session()
                .submit_prompt_with_input(zen_agent_app::SubmitPromptInput {
                    session_id: id,
                    turn_id: Some(turn),
                    prompt_text: "读取指南".into(),
                    skill_names: vec![],
                })
                .await
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), model.entered.notified()).await?;
    app.session()
        .cancel_turn(zen_agent_app::CancelTurnInput {
            session_id: session.session_id,
            turn_id: turn,
            reason: "fixture cancellation".into(),
            request_id: uuid::Uuid::new_v4().to_string(),
        })
        .await?;
    assert!(running.await?.is_err());
    let r = store
        .usage(&KnowledgeUsageQuery {
            workspace_id: session.workspace_id,
            days: 7,
        })
        .await?;
    assert_eq!((r.fetched, r.consumed, r.cited), (1, 0, 0));
    Ok(())
}

#[tokio::test]
async fn citation_is_not_recorded_when_final_event_cannot_commit() -> Result<()> {
    let (files, app, store, _tracker, _model) =
        runtime_support::runtime(true, false, false).await?;
    let raw = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        files.temp.path().join("tracking.sqlite").display()
    ))
    .await?;
    sqlx::query("CREATE TRIGGER fixture_final_failure BEFORE INSERT ON runtime_events WHEN NEW.event_kind='AssistantTurnCompleted' BEGIN SELECT RAISE(ABORT,'fixture final persistence failure'); END").execute(&raw).await?;
    let session = app.session().start_session().await?;
    assert!(app
        .session()
        .submit_prompt(session.session_id, "核对指南".into())
        .await
        .is_err());
    let r = store
        .usage(&KnowledgeUsageQuery {
            workspace_id: session.workspace_id,
            days: 7,
        })
        .await?;
    assert_eq!((r.fetched, r.consumed, r.cited), (1, 1, 0));
    Ok(())
}

pub struct HungUse(pub SqliteRuntimeStateStore);
#[async_trait::async_trait]
impl KnowledgeFeedbackStorePort for HungUse {
    async fn record_use(&self, _: &KnowledgeUseEvent) -> Result<()> {
        std::future::pending().await
    }
    async fn record_feedback(
        &self,
        o: &RetrievalOwner,
        origin: KnowledgeFeedbackOrigin,
        i: &KnowledgeFeedbackInput,
    ) -> Result<KnowledgeFeedbackReceipt> {
        self.0.record_feedback(o, origin, i).await
    }
    async fn usage(&self, q: &KnowledgeUsageQuery) -> Result<KnowledgeUsageReport> {
        self.0.usage(q).await
    }
    async fn prune(&self, now: OffsetDateTime, limit: u16) -> Result<u32> {
        self.0.prune(now, limit).await
    }
    async fn set_retention_days(&self, days: u8) -> Result<()> {
        self.0.set_retention_days(days).await
    }
    async fn note_dropped(&self, w: &str) -> Result<()> {
        self.0.note_dropped(w).await
    }
}

#[tokio::test]
async fn a_hung_diagnostic_write_returns_within_the_50ms_logical_budget() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let tracker = KnowledgeUseTracker::new(Arc::new(HungUse(store)));
    tracker.set_enabled(true).await;
    tokio::time::pause();
    let start = tokio::time::Instant::now();
    assert!(tracker
        .search_completed(&owner(), "search", 0, None)
        .await
        .is_err());
    assert!(
        start.elapsed() <= std::time::Duration::from_millis(50),
        "logical elapsed {:?}",
        start.elapsed()
    );
    assert_eq!(tracker.diagnostics().dropped, 1);
    tokio::time::resume();
    Ok(())
}

#[tokio::test]
async fn failed_attempt_then_actual_retry_is_counted_once() -> Result<()> {
    let (_files, app, store, _tracker, model) =
        runtime_support::runtime(true, false, false).await?;
    model
        .retry_once
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let session = app.session().start_session().await?;
    app.session()
        .submit_prompt(session.session_id, "核对指南".into())
        .await?;
    assert_eq!(model.state.lock().unwrap().2.len(), 4);
    let r = store
        .usage(&KnowledgeUsageQuery {
            workspace_id: session.workspace_id,
            days: 7,
        })
        .await?;
    assert_eq!((r.fetched, r.consumed, r.cited), (1, 1, 1));
    Ok(())
}

#[tokio::test]
async fn changed_or_deleted_file_records_fetch_failure_and_no_consumption() -> Result<()> {
    for remove in [false, true] {
        let (files, app, store, _tracker, model) =
            runtime_support::runtime(true, false, false).await?;
        for name in ["guide.md", "other.md"] {
            model
                .mutations
                .lock()
                .unwrap()
                .push((files.temp.path().join("docs").join(name), remove));
        }
        let session = app.session().start_session().await?;
        let _ = app
            .session()
            .submit_prompt(session.session_id, "核对指南".into())
            .await;
        let r = store
            .usage(&KnowledgeUsageQuery {
                workspace_id: session.workspace_id,
                days: 7,
            })
            .await?;
        assert_eq!(
            (r.searches, r.fetch_failed, r.fetched, r.consumed, r.cited),
            (1, 1, 0, 0, 0)
        );
    }
    Ok(())
}
