mod common;
#[path = "../../zen-agent-app/tests/remote_common/mod.rs"]
mod remote_common;
use anyhow::Result;
use remote_common::*;
use serde_json::json;
use std::sync::atomic::Ordering;
#[tokio::test]
async fn http_cancel_is_accepted_before_actual_stop_and_queryable_afterwards() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    f.control.model_blocked.store(true, Ordering::SeqCst);
    f.control.model_uncancellable.store(true, Ordering::SeqCst);
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("one"))
        .await?;
    f.control.model_started.acquire().await?.forget();
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.service.clone()));
    let path = format!("/api/v1/sessions/{}/turns/{}", s.session_id, r.turn_id);
    let (status, body) = common::request(
        router.clone(),
        "POST",
        &format!("{path}/cancel"),
        "fixture-a",
        json!({}),
    )
    .await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["status"], "cancelling");
    assert_eq!(body["execution_blocked"], true);
    f.control.model_release.add_permits(1);
    f.terminal(&s.session_id, &r.turn_id).await?;
    let (status, body) =
        common::request(router.clone(), "GET", &path, "fixture-a", json!(null)).await;
    assert_eq!(status, 200);
    assert_eq!(body["status"], "cancelled");
    assert_eq!(body["execution_blocked"], false);
    assert_eq!(
        common::request(
            router.clone(),
            "POST",
            &format!("{path}/cancel"),
            "fixture-a",
            json!({})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        common::request(
            router,
            "POST",
            &format!("{path}/cancel"),
            "fixture-b",
            json!({})
        )
        .await
        .0,
        404
    );
    Ok(())
}

#[tokio::test]
async fn cancel_rejects_unknown_fields_and_an_oversized_stream() -> Result<()> {
    let f = Fixture::new().await?;
    let s = f.session().await?;
    let r = f
        .service
        .remote_sessions()
        .accept_message(&f.principal(), &s.session_id, message("done"))
        .await?;
    f.terminal(&s.session_id, &r.turn_id).await?;
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.service.clone()));
    let path = format!(
        "/api/v1/sessions/{}/turns/{}/cancel",
        s.session_id, r.turn_id
    );
    assert_eq!(
        common::request(
            router.clone(),
            "POST",
            &path,
            "fixture-a",
            json!({"owner":"b"})
        )
        .await
        .0,
        422
    );
    use tower::ServiceExt;
    let stream = futures::stream::iter(vec![
        Ok::<_, std::io::Error>(" ".repeat(40000)),
        Ok(" ".repeat(40000)),
    ]);
    let request = common::req(
        "POST",
        &path,
        "fixture-a",
        axum::body::Body::from_stream(stream),
    );
    assert_eq!(
        common::response(router.oneshot(request).await?).await.0,
        413
    );
    Ok(())
}
