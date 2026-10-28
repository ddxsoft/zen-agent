use super::*;
use std::time::Duration;

async fn pool(f: &Product) -> Result<sqlx::SqlitePool> {
    Ok(sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        f.base
            .layout
            .state_db_path
            .join("runtime-v0200.sqlite3")
            .to_string_lossy()
            .replace('\\', "/")
    ))
    .await?)
}
async fn execution(f: &Product, request: &str) -> Result<String> {
    let pool = pool(f).await?;
    let id = sqlx::query_scalar(
        "SELECT requested_execution_id FROM scoped_approval_requests_v1 WHERE request_id=?",
    )
    .bind(request)
    .fetch_one(&pool)
    .await?;
    pool.close().await;
    Ok(id)
}
async fn starts(f: &Product, id: &str) -> Result<i64> {
    let pool = pool(f).await?;
    let count = sqlx::query_scalar("SELECT COUNT(*) FROM execution_audit_events_v1 WHERE execution_id=? AND event_kind='STARTING_RECORDED'").bind(id).fetch_one(&pool).await?;
    pool.close().await;
    Ok(count)
}
pub async fn diagnostics(f: &Product) -> Result<Value> {
    let pool = pool(f).await?;
    let intents: Vec<(String,String,Option<String>)> = sqlx::query_as("SELECT execution_id,lifecycle_state,final_reason_code FROM execution_intents_v1 ORDER BY created_at LIMIT 32").fetch_all(&pool).await?;
    let breaker: Vec<(String, i64, Option<String>)> =
        sqlx::query_as("SELECT breaker_state,epoch,reason_code FROM effect_audit_breaker_v1")
            .fetch_all(&pool)
            .await?;
    let incidents: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT execution_id,reason_code,incident_state FROM audit_breaker_incidents_v1 LIMIT 32",
    )
    .fetch_all(&pool)
    .await?;
    pool.close().await;
    Ok(json!({"intents":intents,"breaker":breaker,"incidents":incidents}))
}
async fn pending(f: &Product, output: &str) -> Result<(String, String, String)> {
    let accepted = create(
        f,
        output,
        &json!({"client_export_id":uuid::Uuid::new_v4(),"format":"pdf","layout_id":"report-a4-v1"}),
    )
    .await?;
    let path = format!(
        "/api/v1/document-exports/{}",
        accepted["export_id"].as_str().unwrap()
    );
    let pending = f.phase(&path, "awaiting_approval").await?;
    let request = pending["approval"]["request_id"]
        .as_str()
        .context("live.lifecycle_approval")?
        .to_owned();
    Ok((path, execution(f, &request).await?, request))
}
async fn cancel(f: &Product, path: &str) -> Result<Value> {
    let (status, response) = f
        .base
        .request("POST", &format!("{path}/cancel"), json!({}))
        .await?;
    ensure!(
        [200, 202].contains(&status),
        "live.cancel:{status}:{response}"
    );
    let cancelled = f.phase(path, "cancelled").await?;
    ensure!(
        cancelled["execution_blocked"] == false,
        "live.cancel_unconfirmed:{cancelled}"
    );
    Ok(cancelled)
}
async fn during_render(f: &Product, execution: &str) -> Result<()> {
    let output = f
        .base
        .layout
        .profile_dir
        .join("sandbox-runtime/sandbox/docker")
        .join(execution)
        .join("output");
    tokio::time::timeout(Duration::from_secs(25), async {
        loop {
            // A real rasterized first page proves rendering has started; the
            // absent final page/manifest proves publication has not finished.
            if output.join("page-001.png").exists()
                && !output.join("page-004.png").exists()
                && !output.join("manifest.json").exists()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .context("live.actual_render_not_observed")?;
    Ok(())
}
struct Control {
    cli: PathBuf,
    endpoint: String,
    service: String,
}
impl Control {
    fn new(f: &Product) -> Result<Self> {
        use sha2::{Digest, Sha256};
        let config: Value = serde_json::from_slice(&std::fs::read(variable(
            "ZEN_AGENT_DOCUMENT_DOCKER_PROFILE",
        )?)?)?;
        let policy = zen_agent_adapters::inspect_docker_service_root_policy(
            &f.base.layout.profile_dir.join("sandbox-runtime"),
        )?;
        let mut hash = Sha256::new();
        hash.update(b"zen-agent-docker-service-instance-v1\0");
        hash.update(policy.root.to_string_lossy().as_bytes());
        hash.update(b"\0");
        hash.update(policy.service_identity.as_bytes());
        for writer in policy.allowed_write_principals {
            hash.update(b"\0");
            hash.update(writer.as_bytes());
        }
        Ok(Self {
            cli: config["control"]["cli_path"].as_str().unwrap().into(),
            endpoint: config["control"]["endpoint"].as_str().unwrap().into(),
            service: format!("sha256:{:x}", hash.finalize()),
        })
    }
    async fn command(&self, args: &[String]) -> Result<String> {
        let mut command = tokio::process::Command::new(&self.cli);
        command
            .args(["--host", &self.endpoint])
            .args(args)
            .env_clear()
            .kill_on_drop(true);
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        let result = tokio::time::timeout(Duration::from_secs(15), command.output()).await??;
        ensure!(
            result.status.success() && result.stdout.len() <= 1024 * 1024,
            "live.control_failed:{}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(String::from_utf8(result.stdout)?)
    }
    async fn absent(&self) -> Result<()> {
        let found = self
            .command(&[
                "ps".into(),
                "-aq".into(),
                "--filter".into(),
                format!("label=io.zen-agent.service={}", self.service),
            ])
            .await?;
        ensure!(
            found.trim().is_empty(),
            "live.owned_container_retained:{found}"
        );
        Ok(())
    }
}
pub async fn run(f: &Product, child: &mut tokio::process::Child, output: &str) -> Result<Value> {
    let control = Control::new(f)?;
    let (path, waiting_execution, request) = pending(f, output).await?;
    cancel(f, &path).await?;
    ensure!(
        approve(f, &request).await.is_err(),
        "live.late_approval_accepted"
    );
    ensure!(
        starts(f, &waiting_execution).await? == 0,
        "live.cancelled_waiter_dispatched"
    );
    control.absent().await?;
    eprintln!("DOCUMENT_LIVE_STEP waiting_cancel_verified");
    let (path, render_execution, request) = pending(f, output).await?;
    approve(f, &request).await?;
    during_render(f, &render_execution).await?;
    cancel(f, &path).await?;
    ensure!(
        starts(f, &render_execution).await? == 1,
        "live.render_start_count"
    );
    control.absent().await?;
    eprintln!("DOCUMENT_LIVE_STEP render_cancel_verified");
    let (path, crash_execution, request) = pending(f, output).await?;
    approve(f, &request).await?;
    during_render(f, &crash_execution).await?;
    let abandoned = staging_paths(f)?;
    kill(child).await?;
    *child = f.base.child()?;
    f.ready(child).await?;
    let interrupted = f.phase(&path, "interrupted").await?;
    ensure!(
        interrupted["execution_blocked"] == false && interrupted["file_url"].is_null(),
        "live.crash_not_recovered:{interrupted}"
    );
    ensure!(
        starts(f, &crash_execution).await? == 1,
        "live.crash_redispatched"
    );
    ensure!(
        abandoned.iter().all(|path| !path.exists()),
        "live.crash_staging_retained"
    );
    control.absent().await?;
    eprintln!("DOCUMENT_LIVE_STEP active_crash_verified");
    Ok(
        json!({"waiting_cancel":{"execution_id":waiting_execution,"starts":0,"late_approval_rejected":true},"render_cancel":{"execution_id":render_execution,"starts":1,"real_first_page_observed":true},"active_crash":{"execution_id":crash_execution,"starts":1,"phase":"interrupted","execution_blocked":false,"staging_removed":true},"owned_containers":0}),
    )
}
