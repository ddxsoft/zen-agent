mod common;
use anyhow::Result;
use common::*;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use time::OffsetDateTime;
use zen_agent_ports::mobile_access::AccessStorePort;
#[tokio::test]
async fn tool_call_persists_receipt_before_200() -> Result<()> {
    let f = Fixture::new().await?;
    let (status, body) = f
        .request("POST", "/api/v1/tool-calls", command("one"))
        .await;
    assert_eq!(status, 200, "{body}");
    let id = body["result_id"].as_str().unwrap();
    assert!(f
        .store
        .get_receipt(&owner("a"), id, OffsetDateTime::now_utc())
        .await?
        .is_some());
    assert_eq!(body["schema_version"], "mobile-api-v1");
    assert_eq!(body["receipt_schema_version"], "result-receipt-v1");
    assert_eq!(body["kind"], "echo");
    assert_eq!(body["data"], json!({"value":0.9741978540146911}));
    assert_eq!(body["provenance"], json!({"release":"v1"}));
    assert_eq!(body["warnings"], json!(["fixture warning"]));
    assert_eq!(body.as_object().unwrap().len(), 11);
    assert!(f.app.task().list_tasks().await?.is_empty());
    assert!(f
        .app
        .session()
        .list_sessions(100, None)
        .await?
        .items
        .is_empty());
    assert_eq!(f.control.models.load(Ordering::SeqCst), 0);
    Ok(())
}
#[tokio::test]
async fn request_key_replay_does_not_rerun_core() -> Result<()> {
    let f = Fixture::new().await?;
    let first = f
        .request("POST", "/api/v1/tool-calls", command("one"))
        .await;
    assert_eq!(first.0, 200);
    let second = f
        .request("POST", "/api/v1/tool-calls", command("one"))
        .await;
    assert_eq!(second, first);
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 1);
    let mut changed = command("one");
    changed["arguments"] = json!({"text":"changed"});
    assert_eq!(
        f.request("POST", "/api/v1/tool-calls", changed).await.0,
        409
    );
    assert_eq!(
        request(
            f.router(),
            "GET",
            &format!(
                "/api/v1/tool-results/{}",
                first.1["result_id"].as_str().unwrap()
            ),
            "fixture-b",
            json!(null)
        )
        .await
        .0,
        404
    );
    Ok(())
}
#[tokio::test]
async fn storage_failure_never_returns_result_id() -> Result<()> {
    let f = Fixture::new().await?;
    let pool = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(f.db_path()),
    )
    .await?;
    sqlx::query("CREATE TRIGGER fail_receipt BEFORE INSERT ON receipts BEGIN SELECT RAISE(ABORT,'fixture failure'); END").execute(&pool).await?;
    let (status, body) = f
        .request("POST", "/api/v1/tool-calls", command("one"))
        .await;
    assert_eq!(status, 503);
    assert!(body.get("result_id").is_none());
    assert_eq!(f.receipt_count().await?, 0);
    assert!(!body.to_string().contains("fixture failure"));
    Ok(())
}
#[tokio::test]
async fn invalid_authoritative_result_never_gets_a_receipt() -> Result<()> {
    let f = Fixture::new().await?;
    f.control.invalid.store(true, Ordering::SeqCst);
    let (status, body) = f
        .request("POST", "/api/v1/tool-calls", command("one"))
        .await;
    assert_eq!(status, 502);
    assert_eq!(body["error"]["code"], "invalid_result");
    assert_eq!(f.receipt_count().await?, 0);
    Ok(())
}
#[tokio::test]
async fn two_calls_fill_capacity_and_deadline_does_not_release_live_work() -> Result<()> {
    let f = Fixture::new().await?;
    f.control.blocked.store(true, Ordering::SeqCst);
    let one = tokio::spawn(request(
        f.router(),
        "POST",
        "/api/v1/tool-calls",
        "fixture-a",
        command("one"),
    ));
    let two = tokio::spawn(request(
        f.router(),
        "POST",
        "/api/v1/tool-calls",
        "fixture-a",
        command("two"),
    ));
    f.control.started.acquire_many(2).await?.forget();
    assert_eq!(
        f.request("POST", "/api/v1/tool-calls", command("three"))
            .await
            .0,
        429
    );
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(16)).await;
    assert_eq!(one.await?.0, 504);
    assert_eq!(two.await?.0, 504);
    tokio::time::resume();
    assert_eq!(
        f.request("POST", "/api/v1/tool-calls", command("three"))
            .await
            .0,
        429
    );
    f.control.release.add_permits(2);
    let gate = f.app.tool_execution_gate().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while gate.inflight() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert_eq!(f.receipt_count().await?, 0);
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 2);
    Ok(())
}
#[tokio::test]
async fn loopback_tcp_success_commits_before_returning_body() -> Result<()> {
    let f = Fixture::new().await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let app = f.router();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let response = reqwest::Client::new()
        .post(format!("http://{address}/api/v1/tool-calls"))
        .header("host", "mobile.fixture")
        .bearer_auth("fixture-a")
        .json(&command("tcp"))
        .send()
        .await?;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await?;
    assert!(f
        .store
        .get_receipt(
            &owner("a"),
            body["result_id"].as_str().unwrap(),
            OffsetDateTime::now_utc()
        )
        .await?
        .is_some());
    server.abort();
    Ok(())
}
#[tokio::test]
async fn historical_receipt_kind_survives_binding_removal() -> Result<()> {
    use std::sync::Arc;
    use zen_agent_app::mobile_access::service::{MobileAccessConfig, MobileAccessService};
    use zen_agent_http::{router, HttpState};
    let f = Fixture::new().await?;
    let (_, first) = f
        .request("POST", "/api/v1/tool-calls", command("one"))
        .await;
    let pool = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(f.db_path()),
    )
    .await?;
    sqlx::query("UPDATE receipts SET body=json_remove(body,'$.kind')")
        .execute(&pool)
        .await?;
    let stored = f
        .store
        .get_receipt(
            &owner("a"),
            first["result_id"].as_str().unwrap(),
            OffsetDateTime::now_utc(),
        )
        .await?
        .unwrap();
    assert_eq!(stored.kind, "echo");
    let service = MobileAccessService::new(
        MobileAccessConfig {
            workspace_id: "default".into(),
            workspace_root: f.dir.path().to_owned(),
            public_base_url: "https://mobile.fixture".into(),
        },
        f.identity.clone(),
        Arc::new(EmptyBindings),
        f.admission.clone(),
        f.store.clone(),
        f.app.clone(),
    )?;
    let app = router(HttpState::new(Arc::new(service)));
    let (status, body) = request(
        app,
        "GET",
        &format!("/api/v1/tool-results/{}", stored.id),
        "fixture-a",
        json!(null),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body, first);
    Ok(())
}
#[tokio::test]
async fn agent_and_http_share_the_same_tool_capacity() -> Result<()> {
    let f = Fixture::new().await?;
    f.control.blocked.store(true, Ordering::SeqCst);
    let http = tokio::spawn(request(
        f.router(),
        "POST",
        "/api/v1/tool-calls",
        "fixture-a",
        command("http"),
    ));
    let session = f.app.session().start_session().await?;
    let app = f.app.clone();
    let agent = tokio::spawn(async move {
        app.session()
            .submit_prompt(
                session.session_id,
                "tool:mcp.fixture.echo {\"request_id\":\"agent\"}".into(),
            )
            .await
    });
    f.control.started.acquire_many(2).await?.forget();
    assert_eq!(
        f.request("POST", "/api/v1/tool-calls", command("third"))
            .await
            .0,
        429
    );
    f.control.release.add_permits(2);
    assert_eq!(http.await?.0, 200);
    agent.await??;
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 2);
    Ok(())
}
#[tokio::test]
async fn disconnected_tcp_handler_leaves_execution_supervised_and_discards_its_late_result(
) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let f = Fixture::new().await?;
    f.control.blocked.store(true, Ordering::SeqCst);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let app = f.router();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let mut stream = tokio::net::TcpStream::connect(address).await?;
    let body = command("disconnected").to_string();
    let wire=format!("POST /api/v1/tool-calls HTTP/1.1\r\nHost: mobile.fixture\r\nAuthorization: Bearer fixture-a\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len());
    stream.write_all(wire.as_bytes()).await?;
    f.control.started.acquire().await?.forget();
    drop(stream);
    let second = tokio::spawn(request(
        f.router(),
        "POST",
        "/api/v1/tool-calls",
        "fixture-a",
        command("live"),
    ));
    f.control.started.acquire().await?.forget();
    assert_eq!(
        f.request("POST", "/api/v1/tool-calls", command("third"))
            .await
            .0,
        429
    );
    f.control.release.add_permits(2);
    assert_eq!(second.await?.0, 200);
    let gate = f.app.tool_execution_gate().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while gate.inflight() > 0 || f.service.inflight_tool_calls() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert_eq!(f.receipt_count().await?, 1);
    assert_eq!(f.control.finished.load(Ordering::SeqCst), 2);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn a_flat_result_from_another_domain_remains_complete() -> Result<()> {
    let f = Fixture::with_flat_payload().await?;
    let (status, body) = f
        .request("POST", "/api/v1/tool-calls", command("flat"))
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["data"],
        json!({"request_id":"flat","value":0.9741978540146911,"provenance":{"release":"v1"}})
    );
    assert!(body["provenance"]["schema_digest"].is_string());
    Ok(())
}
struct OversizedAdmission(
    std::sync::Arc<zen_agent_adapters::mobile_access::admission::McpResultAdmission>,
);
impl zen_agent_ports::mobile_access::ResultAdmissionPort for OversizedAdmission {
    fn validate_input(
        &self,
        b: &zen_agent_domain::mobile_access::ToolBinding,
        a: &Value,
    ) -> zen_agent_domain::mobile_access::AccessResult<()> {
        self.0.validate_input(b, a)
    }
    fn admit(
        &self,
        b: &zen_agent_domain::mobile_access::ToolBinding,
        a: &Value,
        r: &zen_agent_ports::ToolExecutionResult,
    ) -> zen_agent_domain::mobile_access::AccessResult<
        zen_agent_domain::mobile_access::VerifiedToolResult,
    > {
        let mut v = self.0.admit(b, a, r)?;
        v.payload["data"]["padding"] = json!("x".repeat(65536));
        Ok(v)
    }
}
#[tokio::test]
async fn final_http_budget_is_checked_before_receipt_commit() -> Result<()> {
    use std::sync::Arc;
    use zen_agent_app::mobile_access::service::{MobileAccessConfig, MobileAccessService};
    use zen_agent_http::{router, HttpState};
    let f = Fixture::new().await?;
    let service = MobileAccessService::new(
        MobileAccessConfig {
            workspace_id: "default".into(),
            workspace_root: f.dir.path().to_owned(),
            public_base_url: "https://mobile.fixture".into(),
        },
        f.identity.clone(),
        f.registry.clone(),
        Arc::new(OversizedAdmission(f.admission.clone())),
        f.store.clone(),
        f.app.clone(),
    )?;
    let (status, body) = request(
        router(HttpState::new(Arc::new(service))),
        "POST",
        "/api/v1/tool-calls",
        "fixture-a",
        command("large"),
    )
    .await;
    assert_eq!(status, 413);
    assert_eq!(body["error"]["code"], "result_too_large");
    assert!(body.get("result_id").is_none());
    assert_eq!(f.receipt_count().await?, 0);
    Ok(())
}
#[tokio::test]
async fn disabled_member_stops_a_waiting_http_call_within_one_recheck_interval() -> Result<()> {
    let f = Fixture::new().await?;
    f.control.blocked.store(true, Ordering::SeqCst);
    let mut job = tokio::spawn(request(
        f.router(),
        "POST",
        "/api/v1/tool-calls",
        "fixture-a",
        command("disabled"),
    ));
    f.control.started.acquire().await?.forget();
    f.control.enabled.store(false, Ordering::SeqCst);
    let result = tokio::time::timeout(std::time::Duration::from_secs(2), &mut job).await;
    f.control.release.add_permits(1);
    let (status, body) = result??;
    assert_eq!(status, 403);
    assert_eq!(body["error"]["code"], "member_disabled");
    assert_eq!(f.receipt_count().await?, 0);
    Ok(())
}
