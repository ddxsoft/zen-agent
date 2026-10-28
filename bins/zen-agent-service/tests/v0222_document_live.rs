//! Explicit local Docker gate. No engine replacement or preconstructed Ready data.
#[path = "support/readonly_git_live_support.rs"]
#[allow(dead_code)]
mod docker_support;
#[path = "support/document_live_lifecycle.rs"]
mod lifecycle;
mod mobile_common;
#[path = "support/document_product.rs"]
mod support;
#[cfg(windows)]
#[path = "support/document_windows_process.rs"]
mod windows_process;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::atomic::Ordering};
use support::*;

fn variable(name: &str) -> Result<String> {
    std::env::var(name).with_context(|| format!("BLOCKED:{name}"))
}
fn configure(f: &Product) -> Result<()> {
    let lock = PathBuf::from(variable("ZEN_AGENT_DOCUMENT_ENGINE_LOCK")?);
    let workload = PathBuf::from(variable("ZEN_AGENT_DOCUMENT_WORKLOAD")?);
    let mut docker: Value = serde_json::from_slice(&std::fs::read(variable(
        "ZEN_AGENT_DOCUMENT_DOCKER_PROFILE",
    )?)?)?;
    let engine: Value = serde_json::from_slice(&std::fs::read(&lock)?)?;
    let assets = f.base.layout.profile_dir.join("document-assets");
    std::fs::create_dir(&assets)?;
    docker_support::protect(&assets)?;
    let bundle = assets.join("workload");
    std::fs::create_dir(&bundle)?;
    for name in ["manifest.json", "zen-agent-document-worker"] {
        std::fs::copy(workload.join(name), bundle.join(name))?;
    }
    std::fs::copy(lock, assets.join("engine-lock.json"))?;
    let runtime = f.base.layout.profile_dir.join("sandbox-runtime");
    std::fs::create_dir(&runtime)?;
    docker_support::protect(&runtime)?;
    let identity = runtime.join("image-identity.json");
    std::fs::copy(
        docker["image_identity"]["metadata_path"]
            .as_str()
            .context("live.image_metadata")?,
        &identity,
    )?;
    docker["image_identity"]["metadata_path"] = json!(identity);
    f.update_profile(|p|{
        p["mobile_http"]["document_delivery"]=json!({"enabled":true,"engine_lock_file":assets.join("engine-lock.json"),"image_id":engine["engine"]["image_digest"]});
        p["mobile_http"]["shutdown_grace_seconds"]=json!(2);
        p["sandbox"]=json!({"enabled":true,"security_schema_revision":"v0.20.0-m2","fallback":"deny","routing":{"local_interactive":"docker_required","acp":"docker_required","channel":"docker_required","scheduler":"docker_required","untrusted_extension":"docker_required","local_executable":"docker_required","mcp_stdio":"docker_required"},"docker":docker,"windows_native":null,"linux_native":null,"host_elevation":null});
        p["approval"]=json!({"enabled":true,"preset":"supervised","request_ttl_seconds":600,"default_decision_on_timeout":"deny","allowed_scopes":["once","session","exact_rule"],"session_grant_ttl_seconds":28800,"exact_rule_grant_ttl_seconds":86400,"require_execution_audit":true,"background_without_operator":"deny","risk_rules":{"read":"allow","workspace_write":"approve","process_execute":"approve","network":"approve_once","install":"approve_once","destructive":"approve_once","credential_access":"deny","host_elevation":"approve_once"}});
    })
}
async fn approve(f: &Product, id: &str) -> Result<()> {
    zen_agent_client::respond_approval_scoped(
        format!("http://{}", f.base.grpc),
        zen_agent_client::ScopedApprovalResponseRequest {
            approval_request_id: id.into(),
            session_id: String::new(),
            turn_id: String::new(),
            tool_call_id: String::new(),
            request_id: String::new(),
            decision: "approve".into(),
            note: "explicit document development gate".into(),
            approval_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
        },
    )
    .await?;
    Ok(())
}
async fn create(f: &Product, output: &str, command: &Value) -> Result<Value> {
    let (status, r) = f
        .base
        .request(
            "POST",
            &format!("/api/v1/outputs/{output}/exports"),
            command.clone(),
        )
        .await?;
    ensure!(status == 202, "live.export:{status}:{r}");
    Ok(r)
}
fn staging_paths(f: &Product) -> Result<Vec<PathBuf>> {
    Ok(
        std::fs::read_dir(f.base.layout.profile_dir.join("sandbox-runtime"))?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("git-execution-")
            })
            .collect(),
    )
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicit clean-candidate runner, verified fixed image and private Docker control"]
async fn v0222_document_live_end_to_end() -> Result<()> {
    let evidence = PathBuf::from(variable("ZEN_AGENT_DOCUMENT_EVIDENCE")?);
    ensure!(
        evidence.is_absolute() && evidence.is_dir(),
        "BLOCKED:evidence_root"
    );
    let f = Product::new().await?;
    configure(&f)?;
    let mut child = f.base.child()?;
    f.ready(&mut child).await?;
    let result=async {
        let (_,capability)=f.base.request("GET","/api/v1/capabilities",Value::Null).await?;
        ensure!(capability["document_delivery"]["status"]=="enabled","live.engine_unavailable:{capability}");
        eprintln!("DOCUMENT_LIVE_STEP engine_ready");
        let output=f.output().await?; let output_id=output["output_id"].as_str().unwrap();
        eprintln!("DOCUMENT_LIVE_STEP content_ready");
        let baseline=f.counts.model.load(Ordering::SeqCst);ensure!(baseline==1,"live.model_baseline");
        let command=json!({"client_export_id":uuid::Uuid::new_v4(),"format":"pdf","layout_id":"report-a4-v1"});
        let accepted=create(&f,output_id,&command).await?;let id=accepted["export_id"].as_str().unwrap();
        let path=format!("/api/v1/document-exports/{id}");
        let pending=f.phase(&path,"awaiting_approval").await?;
        eprintln!("DOCUMENT_LIVE_STEP awaiting_approval");
        let replay=create(&f,output_id,&command).await?;ensure!(replay["export_id"]==id,"live.replay");
        approve(&f,pending["approval"]["request_id"].as_str().context("live.approval")?).await?;
        eprintln!("DOCUMENT_LIVE_STEP approved");
        let ready=f.phase(&path,"ready").await?;
        let pdf=f.binary(ready["file_url"].as_str().unwrap()).await?; save(&evidence,"report.pdf",&pdf)?;
        let urls=ready["page_urls"].as_array().context("live.page_urls")?;
        ensure!(urls.len()>=3,"live.multiple_pages:{}",urls.len());
        let mut pages=Vec::new();
        for (i,url) in urls.iter().enumerate() {
            let png=f.binary(url.as_str().unwrap()).await?;
            let dimensions=zen_agent_domain::document_delivery::document_png_dimensions(&png)?;
            save(&evidence,&format!("page-{:03}.png",i+1),&png)?;
            pages.push(json!({"page":i+1,"sha256":sha(&png),"bytes":png.len(),"width":dimensions.0,"height":dimensions.1}));
        }
        let ready_replay=create(&f,output_id,&command).await?;ensure!(ready_replay["phase"]=="ready","live.ready_replay");
        let pool=sqlx::SqlitePool::connect(&format!("sqlite://{}",f.base.layout.state_db_path.join("runtime-v0200.sqlite3").to_string_lossy().replace('\\',"/"))).await?;
        let request=pending["approval"]["request_id"].as_str().unwrap();
        let execution:String=sqlx::query_scalar("SELECT requested_execution_id FROM scoped_approval_requests_v1 WHERE request_id=?").bind(request).fetch_one(&pool).await?;
        let starts:i64=sqlx::query_scalar("SELECT COUNT(*) FROM execution_audit_events_v1 WHERE execution_id=? AND event_kind='STARTING_RECORDED'").bind(&execution).fetch_one(&pool).await?;
        ensure!(starts==1,"live.exactly_one_start");pool.close().await;
        let abandoned=staging_paths(&f)?;ensure!(!abandoned.is_empty(),"live.staging_observed");
        kill(&mut child).await?; child=f.base.child()?;f.ready(&mut child).await?;
        ensure!(abandoned.iter().all(|path| !path.exists()),"live.abandoned_staging_retained");
        let after=f.binary(ready["file_url"].as_str().unwrap()).await?;ensure!(after==pdf,"live.restart_pdf");
        for (i,url) in urls.iter().enumerate() {ensure!(sha(&f.binary(url.as_str().unwrap()).await?)==pages[i]["sha256"],"live.restart_page");}
        let lifecycle=lifecycle::run(&f,&mut child,output_id,urls[0].as_str().unwrap()).await?;
        ensure!(f.binary(ready["file_url"].as_str().unwrap()).await?==pdf,"live.blocked_recovery_historical_read");
        ensure!(f.counts.model.load(Ordering::SeqCst)==baseline&&f.counts.validator.load(Ordering::SeqCst)==1,"live.no_regeneration");
        let report=json!({"schema_version":"zen-document-live-v1","status":"BYTES_PASS_PENDING_VISUAL_AND_LIFECYCLE","output_id":output_id,"export_id":id,"execution_id":execution,"model_baseline":baseline,"model_increment":0,"validator_calls":1,"tavily":"not configured in this owned profile; no retrieval request path","start_audit_count":starts,"pdf":{"sha256":sha(&pdf),"bytes":pdf.len()},"pages":pages,"restart_identical":true,"engine":serde_json::from_slice::<Value>(&std::fs::read(variable("ZEN_AGENT_DOCUMENT_ENGINE_LOCK")?)?)?["engine"]});
        let mut report=report;report["lifecycle"]=lifecycle;
        save(&evidence,"observation.json",&serde_json::to_vec_pretty(&report)?)?;
        Ok::<_,anyhow::Error>(())
    }.await;
    if let Err(error) = &result {
        if let Ok(diagnostics) = lifecycle::diagnostics(&f).await {
            save(
                &evidence,
                "failure-audit.json",
                &serde_json::to_vec_pretty(&diagnostics)?,
            )?;
        }
        eprintln!(
            "DOCUMENT_LIVE_FAILURE {error:#}\n{}",
            std::fs::read_to_string(f.base.layout.profile_dir.join("child.log"))
                .unwrap_or_default()
        );
    }
    kill(&mut child).await?;
    result
}
