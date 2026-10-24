mod common;
#[path = "../../zen-agent-app/tests/remote_common/mod.rs"]
mod remote_common;
use anyhow::Result;
use serde_json::json;
use std::sync::atomic::Ordering;
#[tokio::test]
async fn accepted_message_is_queryable_before_202() -> Result<()> {
    let f = remote_common::Fixture::new().await?;
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.service.clone()));
    let (status, session) = common::request(
        router.clone(),
        "POST",
        "/api/v1/sessions",
        "fixture-a",
        json!({"title":"mobile"}),
    )
    .await;
    assert_eq!(status, 201, "{session}");
    let id = session["session_id"].as_str().unwrap();
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let (status, accepted) = common::request(
        router.clone(),
        "POST",
        &format!("/api/v1/sessions/{id}/messages"),
        "fixture-a",
        json!({"client_message_id":"33333333-3333-4333-8333-333333333333","text":"hello","context_refs":[]}),
    )
    .await;
    assert_eq!(status, 202, "{accepted}");
    assert!(accepted["revision"].is_u64());
    assert_eq!(accepted["execution_blocked"], true);
    assert_eq!(accepted.as_object().unwrap().len(), 9);
    let (status, turn) = common::request(
        router.clone(),
        "GET",
        accepted["status_url"].as_str().unwrap(),
        "fixture-a",
        json!(null),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(turn["turn_id"], accepted["turn_id"]);
    assert_eq!(turn, accepted);
    assert!(
        common::request(
            router,
            "GET",
            accepted["status_url"].as_str().unwrap(),
            "fixture-b",
            json!(null)
        )
        .await
        .0 == 404
    );
    f.control.model_release.add_permits(1);
    f.terminal(id, accepted["turn_id"].as_str().unwrap())
        .await?;
    Ok(())
}
#[tokio::test]
async fn session_requests_cannot_choose_identity_workspace_or_skills() -> Result<()> {
    let f = remote_common::Fixture::new().await?;
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.service.clone()));
    assert_eq!(
        common::request(
            router.clone(),
            "POST",
            "/api/v1/sessions",
            "fixture-a",
            json!({"title":"x","workspace":"/tmp"})
        )
        .await
        .0,
        422
    );
    let s = f.session().await?;
    assert_eq!(
        common::request(
            router,
            "POST",
            &format!("/api/v1/sessions/{}/messages", s.session_id),
            "fixture-a",
            json!({"client_message_id":"33333333-3333-4333-8333-333333333333","text":"hi","context_refs":[],"skills":["shell"]})
        )
        .await
        .0,
        422
    );
    Ok(())
}

#[tokio::test]
async fn malformed_client_message_id_is_rejected_before_admission() -> Result<()> {
    let f = remote_common::Fixture::new().await?;
    let s = f.session().await?;
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.service.clone()));
    let (status, _) = common::request(
        router,
        "POST",
        &format!("/api/v1/sessions/{}/messages", s.session_id),
        "fixture-a",
        json!({"client_message_id":"not-uuid","text":"hello","context_refs":[]}),
    )
    .await;
    assert_eq!(status, 422);
    assert_eq!(f.control.models.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn accepted_work_outlives_a_real_tcp_disconnect() -> Result<()> {
    use tokio::io::AsyncWriteExt;
    use zen_agent_domain::mobile_access::PageQuery;
    use zen_agent_ports::mobile_access::AccessStorePort;
    let f = remote_common::Fixture::new().await?;
    let session = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let app = zen_agent_http::router(zen_agent_http::HttpState::new(f.service.clone()));
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let body=json!({"client_message_id":"44444444-4444-4444-8444-444444444444","text":"hello","context_refs":[]}).to_string();
    let mut stream = tokio::net::TcpStream::connect(address).await?;
    stream.write_all(format!("POST /api/v1/sessions/{}/messages HTTP/1.1\r\nHost: mobile.fixture\r\nAuthorization: Bearer fixture-a\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",session.session_id,body.len(),body).as_bytes()).await?;
    f.control.model_started.acquire().await?.forget();
    drop(stream);
    let page = f
        .store
        .list_admissions(
            &remote_common::owner("a"),
            &session.session_id,
            &PageQuery::default(),
        )
        .await?;
    assert_eq!(page.items.len(), 1);
    f.control.model_release.add_permits(1);
    assert_eq!(
        f.terminal(&session.session_id, &page.items[0].turn_id)
            .await?
            .status,
        zen_agent_domain::mobile_access::PublicTurnStatus::Succeeded
    );
    server.abort();
    Ok(())
}
