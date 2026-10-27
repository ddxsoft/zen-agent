#[path = "../../zen-agent-app/tests/support/mobile_outputs.rs"]
mod output_common;
use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use output_common::*;
use serde_json::{json, Value};
use tower::ServiceExt;
use zen_agent_ports::mobile_outputs::OutputStorePort;
async fn call(
    f: &Fixture,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> (u16, Value) {
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.access.clone()));
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "api.example")
        .header("content-type", "application/json");
    if let Some(t) = token {
        request = request.header("authorization", format!("Bearer {t}"));
    }
    let response = router
        .oneshot(
            request
                .body(if body.is_null() {
                    Body::empty()
                } else {
                    Body::from(body.to_string())
                })
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
#[tokio::test]
async fn output_http_preserves_auth_durability_and_client_authority_boundaries() {
    let f = fixture("ok", false).await.unwrap();
    let endpoint = format!("/api/v1/sessions/{}/outputs", f.session_id);
    let body = serde_json::to_value(&f.command).unwrap();
    assert_eq!(
        call(&f, "GET", "/api/v1/outputs", None, Value::Null)
            .await
            .0,
        401
    );
    assert_eq!(
        call(&f, "GET", "/api/v1/outputs", Some("invalid"), Value::Null)
            .await
            .0,
        401
    );
    assert_eq!(
        call(&f, "POST", &endpoint, Some("fixture-b"), body.clone())
            .await
            .0,
        404
    );
    let mut forged = body.clone();
    forged["ready"] = json!(true);
    assert_eq!(
        call(&f, "POST", &endpoint, Some("fixture-a"), forged)
            .await
            .0,
        422
    );
    let mut missing = body.clone();
    missing["preset_id"] = json!("missing");
    assert_eq!(
        call(&f, "POST", &endpoint, Some("fixture-a"), missing)
            .await
            .0,
        422
    );
    let (status, accepted) = call(&f, "POST", &endpoint, Some("fixture-a"), body.clone()).await;
    assert_eq!(status, 202, "{accepted}");
    let id = accepted["output_id"].as_str().unwrap();
    assert!(f
        .store
        .get_output(&f.principal.owner, id)
        .await
        .unwrap()
        .is_some());
    let replay = call(&f, "POST", &endpoint, Some("fixture-a"), body.clone()).await;
    assert_eq!(replay.0, 202);
    assert_eq!(replay.1["output_id"], accepted["output_id"]);
    let mut changed = body.clone();
    changed["question"] = json!("different intent");
    assert_eq!(
        call(&f, "POST", &endpoint, Some("fixture-a"), changed)
            .await
            .0,
        409
    );
    terminal(&f, id).await;
    assert_eq!(
        call(
            &f,
            "GET",
            &format!("/api/v1/outputs/{id}"),
            Some("fixture-b"),
            Value::Null
        )
        .await
        .0,
        404
    );
    let list = call(
        &f,
        "GET",
        "/api/v1/outputs?limit=1",
        Some("fixture-a"),
        Value::Null,
    )
    .await;
    assert_eq!(list.0, 200);
    assert_eq!(list.1["items"][0]["output_id"], id);
    assert!(list.1["items"][0].get("question").is_none());
    assert!(list.1["items"][0]["document"].is_null());
    let cancelled = call(
        &f,
        "POST",
        &format!("/api/v1/outputs/{id}/cancel"),
        Some("fixture-a"),
        Value::Null,
    )
    .await;
    assert_eq!(cancelled.0, 200);
    assert_eq!(cancelled.1["phase"], "ready");
    let capability = call(
        &f,
        "GET",
        "/api/v1/capabilities",
        Some("fixture-a"),
        Value::Null,
    )
    .await;
    assert_eq!(
        capability.1["output_presets"],
        json!([{"id":"plain-output","revision":"1"}])
    );
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        f.contracts
            .directory
            .path()
            .join("access.sqlite3")
            .display()
    ))
    .await
    .unwrap();
    sqlx::query("CREATE TRIGGER fail_output_claim BEFORE INSERT ON outputs BEGIN SELECT RAISE(ABORT,'fixture storage failure'); END").execute(&pool).await.unwrap();
    let mut another = body;
    another["client_output_id"] = json!(uuid::Uuid::new_v4().to_string());
    let (status, error) = call(&f, "POST", &endpoint, Some("fixture-a"), another.clone()).await;
    assert_eq!(status, 503, "{error}");
    assert!(error.get("output_id").is_none());
    assert!(f
        .store
        .find_output(
            &f.principal.owner,
            &f.session_id,
            another["client_output_id"].as_str().unwrap()
        )
        .await
        .unwrap()
        .is_none());
    pool.close().await;
}
