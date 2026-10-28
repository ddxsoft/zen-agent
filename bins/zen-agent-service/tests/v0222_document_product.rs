mod mobile_common;
#[path = "support/document_product.rs"]
mod support;
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use support::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn standard_http_generates_validated_report_and_missing_engine_never_regenerates_content(
) -> Result<()> {
    let f = Product::new().await?;
    f.configure_missing_engine()?;
    let mut child = f.base.child()?;
    f.ready(&mut child).await?;
    let output = f.output().await?;
    ensure!(
        f.counts.model.load(Ordering::SeqCst) == 1
            && f.counts.validator.load(Ordering::SeqCst) == 1
            && f.counts.sources.load(Ordering::SeqCst) == 2,
        "product.actual_chain_counts"
    );
    let id = output["output_id"].as_str().unwrap();
    ensure!(
        output["document"]["provenance"]["report_projection"]["revision"] == "zen-report-v1",
        "product.trusted_projection"
    );
    let (status, c) = f
        .base
        .request("GET", "/api/v1/capabilities", Value::Null)
        .await?;
    ensure!(
        status == 200 && c["document_delivery"]["status"] == "setup_needed",
        "product.capability:{c}"
    );
    let command =
        json!({"client_export_id":uuid::Uuid::new_v4(),"format":"pdf","layout_id":"report-a4-v1"});
    for _ in 0..2 {
        let (status, e) = f
            .base
            .request(
                "POST",
                &format!("/api/v1/outputs/{id}/exports"),
                command.clone(),
            )
            .await?;
        ensure!(
            status == 503 && e["error"]["code"] == "setup_needed",
            "product.missing_engine:{status}:{e}"
        );
    }
    kill(&mut child).await?;
    let mut child = f.base.child()?;
    f.ready(&mut child).await?;
    let (status, reopened) = f
        .base
        .request("GET", &format!("/api/v1/outputs/{id}"), Value::Null)
        .await?;
    ensure!(
        status == 200 && reopened["document"] == output["document"],
        "product.output_restart"
    );
    ensure!(
        f.counts.model.load(Ordering::SeqCst) == 1
            && f.counts.validator.load(Ordering::SeqCst) == 1,
        "product.no_regeneration"
    );
    kill(&mut child).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn actual_validator_rejects_an_unknown_reference_before_any_export() -> Result<()> {
    let f = Product::new().await?;
    f.counts.bad_reference.store(true, Ordering::SeqCst);
    let mut child = f.base.child()?;
    f.ready(&mut child).await?;
    let error = f.output().await.unwrap_err();
    ensure!(
        error.to_string().contains("failed"),
        "product.bad_reference:{error:#}"
    );
    ensure!(
        f.counts.model.load(Ordering::SeqCst) == 1
            && f.counts.validator.load(Ordering::SeqCst) == 1,
        "product.validator_was_called"
    );
    kill(&mut child).await?;
    Ok(())
}
