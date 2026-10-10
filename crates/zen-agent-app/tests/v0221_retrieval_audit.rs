#[path = "support/v0221_runtime.rs"]
mod fixture;
use anyhow::Result;
use fixture::{search_response, RuntimeFixture};
use zen_agent_ports::RuntimeEventStorePort;

#[tokio::test]
async fn failed_fetch_receipt_revokes_only_the_new_snapshot_and_cursor() -> Result<()> {
    let response = fixture::http::FixtureResponse::json(
        serde_json::json!({"results":[{"url":"https://docs.rs/guide","title":"Docs","raw_content":"中文正文".repeat(3000)}],"failed_results":[],"usage":{"credits":1}}),
    );
    let f = RuntimeFixture::start(vec![response]).await?;
    let waiting = f
        .app
        .session()
        .submit_prompt(
            f.session.clone(),
            r#"tool:native.web.fetch {"urls":["https://docs.rs/guide"],"max_output_bytes":4096}"#
                .into(),
        )
        .await?;
    let database = format!(
        "sqlite://{}",
        f.temp
            .path()
            .join("runtime.sqlite3")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let pool = sqlx::SqlitePool::connect(&database).await?;
    sqlx::query("CREATE TRIGGER owned_fetch_receipt_fault BEFORE INSERT ON runtime_events WHEN NEW.event_kind='ToolCallCompleted' BEGIN SELECT RAISE(ABORT,'fixture.receipt_failed'); END").execute(&pool).await?;
    let _ = f
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "exact".into(),
        )
        .await
        .expect_err("receipt fails after real extraction");
    assert_eq!(f.http.request_count(), 1);
    let (snapshots, _) = zen_agent_app::retrieval_test_support::runtime_retained_usage(&f.app);
    assert_eq!(snapshots.snapshots, 0);
    assert_eq!(snapshots.cursors, 0);
    sqlx::query("DROP TRIGGER owned_fetch_receipt_fault")
        .execute(&pool)
        .await?;
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn required_audit_failure_prevents_dispatch_and_post_dispatch_failure_never_retries(
) -> Result<()> {
    for before_dispatch in [true, false] {
        let f = RuntimeFixture::start(vec![search_response()]).await?;
        let waiting = f.search(r#"{"query":"Rust"}"#).await?;
        let database = format!(
            "sqlite://{}",
            f.temp
                .path()
                .join("runtime.sqlite3")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let pool = sqlx::SqlitePool::connect(&database).await?;
        let kind = if before_dispatch {
            "ToolCallStarted"
        } else {
            "ToolCallCompleted"
        };
        sqlx::query(&format!("CREATE TRIGGER owned_audit_fault BEFORE INSERT ON runtime_events WHEN NEW.event_kind='{kind}' BEGIN SELECT RAISE(ABORT,'fixture.required_audit_failed'); END")).execute(&pool).await?;
        let _error = f
            .app
            .task()
            .respond_approval(
                waiting.approval_request_id.unwrap(),
                "approve".into(),
                "exact".into(),
            )
            .await
            .expect_err("journal write fails");
        assert_eq!(f.http.request_count(), usize::from(!before_dispatch));
        let calls = f.app.task().list_task_tool_calls(waiting.task_id).await?;
        assert_eq!(
            calls[0].lifecycle_state, "FAILED",
            "journal failure must leave a terminal retrieval call"
        );
        let session = f
            .app
            .session()
            .get_session(f.session.clone())
            .await?
            .unwrap();
        let (usage, slots) = zen_agent_app::retrieval_test_support::runtime_web_usage(
            &f.app,
            &session.workspace_id,
            &f.session,
        );
        assert_eq!(usage.session_used, u32::from(!before_dispatch));
        assert_eq!(slots, (8, 0));
        sqlx::query("DROP TRIGGER owned_audit_fault")
            .execute(&pool)
            .await?;
        pool.close().await;
    }
    Ok(())
}

#[tokio::test]
async fn real_tool_events_carry_bounded_retrieval_evidence_without_source_or_secret() -> Result<()>
{
    let f = RuntimeFixture::start(vec![search_response()]).await?;
    let waiting = f.search(r#"{"query":"Rust"}"#).await?;
    f.app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "exact".into(),
        )
        .await?;
    let id = zen_agent_domain::SessionId(uuid::Uuid::parse_str(&f.session)?);
    let events = f.store.list_session_events(&id).await?;
    let mut found = 0;
    for event in events.iter().filter(|e| {
        matches!(
            e.event_kind,
            zen_agent_domain::RuntimeEventKind::ToolCallStarted
                | zen_agent_domain::RuntimeEventKind::ToolCallCompleted
        )
    }) {
        let payload: serde_json::Value = serde_json::from_str(&event.payload_json)?;
        if payload["tool_name"] != "native.web.search" {
            continue;
        }
        let audit = &payload["retrieval_evidence"];
        assert_eq!(audit["provider"], "tavily");
        assert_eq!(audit["input_digest"].as_str().unwrap().len(), 64);
        assert!(!audit.to_string().contains("真实来源"));
        assert!(!event.payload_json.contains(fixture::http::SECRET));
        if event.event_kind == zen_agent_domain::RuntimeEventKind::ToolCallStarted {
            assert_eq!(audit["dispatched"], false);
        } else {
            assert_eq!(audit["dispatched"], true);
            assert_eq!(audit["budget_charged_credits"], 1);
            assert_eq!(audit["provider_reported_credits"], 1);
        }
        found += 1;
    }
    assert_eq!(found, 2);
    Ok(())
}

#[tokio::test]
async fn secret_resolution_failure_is_typed_and_conservatively_charged_without_http() -> Result<()>
{
    let f = RuntimeFixture::start(vec![]).await?;
    f.pool
        .fail_secret
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let waiting = f.search(r#"{"query":"Rust"}"#).await?;
    let _error = f
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "exact".into(),
        )
        .await
        .expect_err("secret resolution fails");
    let calls = f.app.task().list_task_tool_calls(waiting.task_id).await?;
    let output: serde_json::Value = serde_json::from_str(calls[0].output_json.as_ref().unwrap())?;
    assert_eq!(calls[0].lifecycle_state, "FAILED");
    assert_eq!(output["dispatched"], true);
    assert_eq!(output["usage"]["budget_charged_credits"], 1);
    assert_eq!(
        output["usage"]["provider_reported_credits"],
        serde_json::Value::Null
    );
    assert!(!output.to_string().contains(fixture::http::SECRET));
    assert_eq!(f.http.request_count(), 0);
    Ok(())
}
