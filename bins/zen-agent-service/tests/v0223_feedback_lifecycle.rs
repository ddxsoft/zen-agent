use anyhow::Result;
use zen_agent_core::KnowledgeFeedbackConfig;
use zen_agent_service::knowledge_feedback::prepare;

#[tokio::test]
async fn default_off_and_unavailable_setup_do_not_start_collection() -> Result<()> {
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let off = prepare(&KnowledgeFeedbackConfig::default(), store.clone()).await;
    assert!(off.deps.is_none());
    assert!(off.start().is_none());
    let failed = prepare(
        &KnowledgeFeedbackConfig {
            enabled: true,
            retention_days: 0,
        },
        store,
    )
    .await;
    assert!(failed.deps.is_none());
    assert!(failed.start().is_none());
    Ok(())
}

#[tokio::test]
async fn one_bounded_batch_runs_per_tick_and_shutdown_preserves_user_labels() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("runtime.sqlite3").display());
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    let mut tx = raw.begin().await?;
    for i in 0..600 {
        sqlx::query("INSERT INTO knowledge_search_runs VALUES(?, 'workspace','session','task','turn','digest','policy',?,0,NULL,0,0,0)")
            .bind(format!("old-{i}")).bind(format!("call-{i}")).execute(&mut *tx).await?;
    }
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    sqlx::query("INSERT INTO knowledge_search_runs VALUES('active','workspace','session','task','turn','digest','policy','active-call',1,NULL,0,?,?)").bind(now).bind(now+86400).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO knowledge_feedback VALUES('feedback','key','fingerprint','active','request',NULL,NULL,'UserFeedback','useful',?,?)").bind(now).bind(now+86400).execute(&mut *tx).await?;
    tx.commit().await?;
    let prepared = prepare(
        &KnowledgeFeedbackConfig {
            enabled: true,
            retention_days: 7,
        },
        store,
    )
    .await;
    let deps = prepared.deps.as_ref().unwrap().clone();
    assert!(deps.enabled());
    let worker = prepared.start().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let remaining: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_search_runs WHERE expires_at=0")
                    .fetch_one(&raw)
                    .await
                    .unwrap();
            if remaining == 100 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await?;
    worker.stop();
    assert!(!deps.enabled());
    worker.shutdown().await?;
    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_search_runs WHERE expires_at=0")
            .fetch_one(&raw)
            .await?;
    assert_eq!(remaining, 100);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM knowledge_feedback WHERE origin='UserFeedback'"
        )
        .fetch_one(&raw)
        .await?,
        1
    );
    assert!(deps
        .service
        .usage(
            &zen_agent_domain::RetrievalOwner {
                user_id: zen_agent_domain::UserId::local_single_user(),
                project_id: None,
                workspace_id: "workspace".into(),
                session_id: zen_agent_domain::SessionId(uuid::Uuid::new_v4()),
                task_id: "task".into(),
                turn_id: "turn".into(),
                authorization_digest: "digest".into()
            },
            7
        )
        .await
        .is_err());
    Ok(())
}
