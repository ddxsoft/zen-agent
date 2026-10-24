mod common;
use anyhow::Result;
use common::*;
use serde_json::json;
use std::sync::atomic::Ordering;
#[tokio::test]
async fn forged_artifact_body_is_rejected() -> Result<()> {
    let f = Fixture::new().await?;
    let (_, r) = f
        .request("POST", "/api/v1/tool-calls", command("one"))
        .await;
    let bad = json!({"source_result_id":r["result_id"],"payload":{"forged":true},"owner":"a"});
    assert_eq!(f.request("POST", "/api/v1/artifacts", bad).await.0, 422);
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 1);
    Ok(())
}
#[tokio::test]
async fn immutable_save_is_idempotent_owned_and_never_recomputes() -> Result<()> {
    let f = Fixture::new().await?;
    let (_, r) = f
        .request("POST", "/api/v1/tool-calls", command("one"))
        .await;
    let input = json!({"source_result_id":r["result_id"],"title":"saved"});
    let (status, first) = f.request("POST", "/api/v1/artifacts", input.clone()).await;
    assert_eq!(status, 201);
    assert_eq!(first["schema_version"], "snapshot-v1");
    assert_eq!(first["payload"]["data"], r["data"]);
    let (status, replay) = f.request("POST", "/api/v1/artifacts", input.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(first, replay);
    let changed = json!({"source_result_id":r["result_id"],"title":"changed"});
    assert_eq!(f.request("POST", "/api/v1/artifacts", changed).await.0, 409);
    let path = format!(
        "/api/v1/artifacts/{}",
        first["artifact_id"].as_str().unwrap()
    );
    assert_eq!(
        request(f.router(), "GET", &path, "fixture-b", json!(null))
            .await
            .0,
        404
    );
    assert_eq!(
        request(f.router(), "POST", "/api/v1/artifacts", "fixture-b", input)
            .await
            .0,
        404
    );
    let (status, page) = f
        .request("GET", "/api/v1/artifacts?kind=echo&limit=1", json!(null))
        .await;
    assert_eq!(status, 200);
    assert_eq!(page["items"], json!([first]));
    assert_eq!(f.control.calls.load(Ordering::SeqCst), 1);
    Ok(())
}
