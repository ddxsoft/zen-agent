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
#[cfg(windows)]
async fn slow_socket(f: &Product, path: &str) -> Result<tokio::net::TcpStream> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let socket = tokio::net::TcpSocket::new_v4()?;
    socket.set_recv_buffer_size(1024)?;
    let mut stream = socket.connect(f.base.http).await?;
    stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: mobile.fixture\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",f.base.token).as_bytes()).await?;
    let mut headers = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !headers.ends_with(b"\r\n\r\n") {
            ensure!(headers.len() < 4096, "live.slow_headers_budget");
            headers.push(stream.read_u8().await?);
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    ensure!(
        headers.starts_with(b"HTTP/1.1 200"),
        "live.slow_status:{}",
        String::from_utf8_lossy(&headers)
    );
    Ok(stream)
}
#[cfg(windows)]
async fn signal_and_slow_downloads(
    f: &Product,
    child: &mut tokio::process::Child,
    output: &str,
    page: &str,
) -> Result<Value> {
    kill(child).await?;
    let service = windows_process::HiddenService::start(f).await?;
    let (path, execution, request) = pending(f, output).await?;
    let first = slow_socket(f, page).await?;
    let second = slow_socket(f, page).await?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()?;
    let response = client
        .get(format!("http://{}{page}", f.base.http))
        .header("host", "mobile.fixture")
        .bearer_auth(&f.base.token)
        .send()
        .await?;
    ensure!(
        response.status() == 429,
        "live.tcp_capacity_not_held:{}",
        response.status()
    );
    drop(response);
    drop(first);
    tokio::time::sleep(Duration::from_millis(200)).await;
    // A dropped real TCP response returns its permit while another slow peer
    // remains connected. The new response is then also held during shutdown.
    let third = slow_socket(f, page).await?;
    let start = std::time::Instant::now();
    service.ctrl_c().await?;
    service.wait().await?;
    let elapsed = start.elapsed();
    ensure!(
        elapsed < Duration::from_secs(6),
        "live.whole_process_shutdown:{elapsed:?}"
    );
    ensure!(
        tokio::net::TcpStream::connect(f.base.http).await.is_err()
            && tokio::net::TcpStream::connect(f.base.grpc).await.is_err(),
        "live.listeners_retained"
    );
    drop(second);
    drop(third);
    drop(service);
    ensure!(
        staging_paths(f)?.is_empty(),
        "live.graceful_staging_retained"
    );
    *child = f.base.child()?;
    f.ready(child).await?;
    let stopped = f.base.request("GET", &path, Value::Null).await?.1;
    ensure!(
        stopped["phase"] == "cancelled" || stopped["phase"] == "interrupted",
        "live.shutdown_waiter:{stopped}"
    );
    ensure!(
        starts(f, &execution).await? == 0,
        "live.shutdown_waiter_dispatched"
    );
    ensure!(
        approve(f, &request).await.is_err(),
        "live.shutdown_late_approval"
    );
    Control::new(f)?.absent().await?;
    eprintln!("DOCUMENT_LIVE_STEP real_signal_and_slow_tcp_verified");
    Ok(
        json!({"signal":"Windows Ctrl+C, isolated hidden console","configured_grace_ms":2000,"whole_process_elapsed_ms":elapsed.as_millis(),"exit_code":0,"tcp_slow_connections":2,"third_download_status":429,"disconnect_releases_permit":true,"listeners_closed":true,"private_staging_remaining":0,"waiting_worker_starts":0}),
    )
}
pub async fn run(
    f: &Product,
    child: &mut tokio::process::Child,
    output: &str,
    page: &str,
) -> Result<Value> {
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
    #[cfg(windows)]
    let shutdown = signal_and_slow_downloads(f, child, output, page).await?;
    #[cfg(not(windows))]
    let shutdown = {
        let _ = page;
        Value::Null
    };
    let (path, crash_execution, request) = pending(f, output).await?;
    approve(f, &request).await?;
    during_render(f, &crash_execution).await?;
    let abandoned = staging_paths(f)?;
    kill(child).await?;
    *child = f.base.child()?;
    f.ready(child).await?;
    let interrupted = f.phase(&path, "interrupted").await?;
    // A crash during an activated nonterminal execution opens the original
    // audit breaker. Automatic restart must preserve that operator-only gate.
    ensure!(
        interrupted["execution_blocked"] == true && interrupted["file_url"].is_null(),
        "live.crash_not_fenced:{interrupted}"
    );
    ensure!(
        starts(f, &crash_execution).await? == 1,
        "live.crash_redispatched"
    );
    ensure!(
        abandoned.iter().all(|path| path.exists()),
        "live.uncertain_staging_removed"
    );
    control.absent().await?;
    let (_, capability) = f
        .base
        .request("GET", "/api/v1/capabilities", Value::Null)
        .await?;
    ensure!(
        capability["document_delivery"]["status"] == "setup_needed",
        "live.crash_admission_reopened:{capability}"
    );
    eprintln!("DOCUMENT_LIVE_STEP active_crash_verified");
    Ok(
        json!({"waiting_cancel":{"execution_id":waiting_execution,"starts":0,"late_approval_rejected":true},"render_cancel":{"execution_id":render_execution,"starts":1,"real_first_page_observed":true},"shutdown":shutdown,"active_crash":{"execution_id":crash_execution,"starts":1,"phase":"interrupted","execution_blocked":true,"private_staging_retained":true,"automatic_admission_rejected":true},"owned_containers":0}),
    )
}
