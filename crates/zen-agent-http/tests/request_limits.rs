mod common;
use anyhow::Result;
use axum::body::Body;
use common::*;
use serde_json::json;
use std::{convert::Infallible, sync::atomic::Ordering};
use tower::ServiceExt;
#[tokio::test]
async fn request_limit_counts_stream_without_content_length() -> Result<()> {
    let f = Fixture::new().await?;
    let stream = futures::stream::iter(
        (0..70).map(|_| Ok::<_, Infallible>(axum::body::Bytes::from(vec![b' '; 1024]))),
    );
    let r = req(
        "POST",
        "/api/v1/tool-calls",
        "fixture-a",
        Body::from_stream(stream),
    );
    assert!(!r.headers().contains_key("content-length"));
    let (status, body) = response(f.router().oneshot(r).await?).await;
    assert_eq!(status, 413);
    assert!(body.get("result_id").is_none());
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 0);
    Ok(())
}
#[tokio::test]
async fn duplicate_json_keys_are_rejected_before_digest() -> Result<()> {
    let f = Fixture::new().await?;
    let raw =
        r#"{"tool_binding_id":"echo","request_id":"one","arguments":{"text":"a","te\u0078t":"b"}}"#;
    let (status, _) = response(
        f.router()
            .oneshot(req(
                "POST",
                "/api/v1/tool-calls",
                "fixture-a",
                Body::from(raw),
            ))
            .await?,
    )
    .await;
    assert_eq!(status, 422);
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 0);
    Ok(())
}
#[tokio::test]
async fn unknown_authority_fields_and_conflicting_request_id_never_execute() -> Result<()> {
    let f = Fixture::new().await?;
    for field in ["endpoint", "owner", "authorization_root"] {
        let mut c = command("one");
        c[field] = json!("forged");
        assert_eq!(f.request("POST", "/api/v1/tool-calls", c).await.0, 422);
    }
    let mut c = command("one");
    c["arguments"] = json!({"request_id":"different"});
    assert_eq!(f.request("POST", "/api/v1/tool-calls", c).await.0, 422);
    assert_eq!(
        f.request(
            "POST",
            "/api/v1/tool-calls",
            json!({"tool_binding_id":"unknown","request_id":"one","arguments":{}})
        )
        .await
        .0,
        403
    );
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn direct_calls_require_registered_http_transport_before_execution() -> Result<()> {
    let f = Fixture::with_transport("sse").await?;
    assert_eq!(
        f.request("POST", "/api/v1/tool-calls", command("one"))
            .await
            .0,
        403
    );
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 0);
    Ok(())
}
