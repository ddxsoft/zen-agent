mod common;
use anyhow::Result;
use axum::{body::Body, http::StatusCode};
use common::*;
use serde_json::json;
use std::sync::atomic::Ordering;
use tower::ServiceExt;
#[tokio::test]
async fn discovery_hides_endpoint_and_credentials() -> Result<()> {
    let f = Fixture::new().await?;
    let (status, me) = f.request("GET", "/api/v1/me", json!(null)).await;
    assert_eq!(status, 200);
    assert_eq!(me["subject"], "a");
    assert_eq!(me["instance_id"], "instance-a");
    let (status, c) = f.request("GET", "/api/v1/capabilities", json!(null)).await;
    assert_eq!(status, 200);
    assert_eq!(
        c["budgets"],
        json!({"max_request_bytes":65536,"max_result_bytes":65536,"tool_concurrency":2,"execution_timeout_seconds":15})
    );
    assert_eq!(c["receipt_retention_seconds"], 86400);
    assert_eq!(c["idempotency_retention_seconds"], 604800);
    assert_eq!(c["events_replay"], false);
    let (status, b) = f.request("GET", "/api/v1/tool-bindings", json!(null)).await;
    assert_eq!(status, 200);
    let row = &b["items"][0];
    assert_eq!(row["id"], "echo");
    assert_eq!(
        row["input_schema"]["properties"]["request_id"]["type"],
        "string"
    );
    assert!(row["output_schema"].is_object());
    let raw = b.to_string();
    for forbidden in [
        "fixture-private-credential",
        "server_id",
        "schema.json",
        f.dir.path().to_str().unwrap(),
    ] {
        assert!(!raw.contains(forbidden), "{forbidden}");
    }
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 0);
    Ok(())
}
#[tokio::test]
async fn authorization_is_header_only_and_forwarded_headers_cannot_select_identity() -> Result<()> {
    let f = Fixture::new().await?;
    for token in ["invalid", "expired"] {
        assert_eq!(
            request(f.router(), "GET", "/api/v1/me", token, json!(null))
                .await
                .0,
            401
        );
    }
    let mut r = req("GET", "/api/v1/me", "fixture-a", Body::empty());
    r.headers_mut()
        .append("authorization", "Bearer fixture-b".parse()?);
    assert_eq!(response(f.router().oneshot(r).await?).await.0, 401);
    let mut r = req("GET", "/api/v1/me", "fixture-a", Body::empty());
    r.headers_mut().insert("x-forwarded-subject", "b".parse()?);
    r.headers_mut()
        .insert("x-forwarded-for", "127.0.0.1".parse()?);
    assert_eq!(
        response(f.router().oneshot(r).await?).await.1["subject"],
        "a"
    );
    assert_ne!(
        f.request("GET", "/api/v1/me?access_token=fixture-a", json!(null))
            .await
            .0,
        StatusCode::OK
    );
    let mut r = req("GET", "/api/v1/me", "fixture-a", Body::empty());
    r.headers_mut().insert("host", "evil.fixture".parse()?);
    r.headers_mut()
        .insert("x-forwarded-host", "mobile.fixture".parse()?);
    assert_eq!(response(f.router().oneshot(r).await?).await.0, 403);
    let mut r = req("GET", "/api/v1/me", "fixture-a", Body::empty());
    r.headers_mut()
        .insert("origin", "https://evil.fixture".parse()?);
    assert_eq!(response(f.router().oneshot(r).await?).await.0, 403);
    f.control.enabled.store(false, Ordering::SeqCst);
    assert_eq!(f.request("GET", "/api/v1/me", json!(null)).await.0, 403);
    Ok(())
}
#[tokio::test]
async fn boolean_schemas_are_presented_as_objects_for_the_public_contract() -> Result<()> {
    for value in [true, false] {
        let f = Fixture::with_boolean_output_schema(value).await?;
        let (status, body) = f.request("GET", "/api/v1/tool-bindings", json!(null)).await;
        assert_eq!(status, 200);
        assert!(body["items"][0]["output_schema"].is_object());
    }
    Ok(())
}
