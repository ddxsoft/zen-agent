use anyhow::Result;
use async_trait::async_trait;
use std::{
    io::{Read, Write},
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::oneshot;
use zen_agent_channeld::{
    config::ChanneldConfig,
    email_poll::{run_email_poll_loop, UnifiedIngressSubmitter},
    run_channeld_runtime,
};
use zen_agent_client::{
    ChannelIngressSubmitSnapshot, IngressKind, UnifiedIngressRequest, UnifiedIngressResult,
    UnifiedIngressSnapshot,
};
use zen_agent_proto::control::{
    health_control_server::{HealthControl, HealthControlServer},
    HealthCheckReply, HealthCheckRequest,
};

struct Submitter {
    calls: Arc<AtomicUsize>,
    mode: &'static str,
}
#[async_trait]
impl UnifiedIngressSubmitter for Submitter {
    async fn submit_ingress(&mut self, _: UnifiedIngressRequest) -> Result<UnifiedIngressSnapshot> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.mode == "blocked" {
            std::future::pending::<()>().await;
        }
        if self.mode == "accepted" {
            return Ok(UnifiedIngressSnapshot {
                ingress_kind: IngressKind::Channel,
                adapter_id: "email.default".into(),
                result: UnifiedIngressResult::Channel(ChannelIngressSubmitSnapshot {
                    session_id: String::new(),
                    task_id: String::new(),
                    task_lifecycle_state: "REVIEW_NEEDED".into(),
                    created_session: false,
                    duplicate_ingress: false,
                    binding_state: "REVIEW_NEEDED".into(),
                    binding_decision_id: String::new(),
                    ingress_diagnostic_id: "synthetic".into(),
                    duplicate_reason: String::new(),
                }),
            });
        }
        anyhow::bail!("synthetic service failure")
    }
}

#[tokio::test(start_paused = true)]
async fn v024_t42_enabled_workers_bind_and_poll_repeatedly() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let checkpoint = dir.path().join("cursor");
    for mode in ["failed", "blocked", "accepted"] {
        std::fs::write(&checkpoint, "private-initial-cursor")?;
        let calls = Arc::new(AtomicUsize::new(0));
        let (stop, stopped) = oneshot::channel();
        let mut config = ChanneldConfig::default().email_poll;
        config.enabled = true;
        config.interval_ms = 50;
        config.checkpoint_path = Some(checkpoint.to_string_lossy().into_owned());
        // The low-level fixture transport is deliberate here; serve must not use it.
        let task = tokio::spawn(run_email_poll_loop(
            config,
            zen_agent_channeld::registry::build_channeld_channel_registry(),
            Submitter {
                calls: calls.clone(),
                mode,
            },
            async {
                let _ = stopped.await;
            },
        ));
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(
            !task.is_finished(),
            "a loop must not exit after one failed batch"
        );
        tokio::time::advance(Duration::from_millis(100)).await;
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        if mode == "failed" {
            assert!(calls.load(Ordering::SeqCst) >= 2);
        }
        assert!(
            !task.is_finished(),
            "successful and empty batches must keep polling too"
        );
        stop.send(()).unwrap();
        let outcome = task.await??;
        assert!(!outcome.checkpoint_advanced);
        assert_eq!(
            std::fs::read_to_string(&checkpoint)?,
            if mode == "accepted" {
                "fixture-mail-2"
            } else {
                "private-initial-cursor"
            }
        );
        let stopped_count = calls.load(Ordering::SeqCst);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(calls.load(Ordering::SeqCst), stopped_count);
    }
    Ok(())
}

fn unused_address() -> Result<SocketAddr> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?)
}
struct Credential(String);
impl Credential {
    fn install() -> Self {
        let name = format!(
            "T42_BRIDGE_{}_{}",
            std::process::id(),
            unused_address().unwrap().port()
        );
        std::env::set_var(&name, "t42-local-fixture-credential-at-least-32-bytes");
        Self(name)
    }
}
impl Drop for Credential {
    fn drop(&mut self) {
        std::env::remove_var(&self.0);
    }
}
fn config(credential: &Credential) -> Result<ChanneldConfig> {
    let mut config = ChanneldConfig::default();
    config.service.channel_bridge_secret_ref = Some(format!("env:{}", credential.0));
    config.service.grpc_endpoint = format!("http://{}", unused_address()?);
    config.service.connect_timeout_ms = 80;
    config.service.request_timeout_ms = 100;
    config.feishu_webhook.enabled = true;
    config.feishu_webhook.listen_addr = unused_address()?.to_string();
    config.health.enabled = true;
    config.health.listen_addr = unused_address()?.to_string();
    config.supervision.initial_backoff_ms = 20;
    config.supervision.max_backoff_ms = 80;
    config.supervision.health_log_interval_ms = 20;
    Ok(config)
}

#[tokio::test]
async fn v024_t42_partial_startup_or_shutdown_drains_workers() -> Result<()> {
    let credential = Credential::install();
    let mut config = config(&credential)?;
    let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    config.feishu_webhook.listen_addr = occupied.local_addr()?.to_string();
    let health = config.health.listen_addr.clone();
    let result = tokio::time::timeout(
        Duration::from_millis(300),
        run_channeld_runtime(config.clone(), std::future::pending()),
    )
    .await;
    assert!(
        result.is_ok(),
        "a bind error must return immediately, not await shutdown"
    );
    assert!(result.unwrap().is_err());
    let rebound = tokio::net::TcpListener::bind(&health).await?;
    drop(rebound);
    config.feishu_webhook.enabled = false;
    config.health.enabled = false;
    let snapshot = run_channeld_runtime(config, async {}).await?;
    assert_eq!(snapshot.listener_state, "disabled");
    assert_eq!(snapshot.poll_state, "disabled");
    assert_eq!(snapshot.service_connection_state, "disabled");
    Ok(())
}

#[derive(Clone)]
struct Healthy {
    online: Arc<AtomicBool>,
}
#[tonic::async_trait]
impl HealthControl for Healthy {
    async fn check(
        &self,
        _: tonic::Request<HealthCheckRequest>,
    ) -> Result<tonic::Response<HealthCheckReply>, tonic::Status> {
        if !self.online.load(Ordering::SeqCst) {
            return Err(tonic::Status::unavailable("synthetic outage"));
        }
        Ok(tonic::Response::new(HealthCheckReply {
            service_name: "zen-agent-service".into(),
            status: "ok".into(),
        }))
    }
}
struct MockService {
    online: Arc<AtomicBool>,
    ingress_calls: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<Result<(), tonic::transport::Error>>,
}
impl MockService {
    async fn start(address: SocketAddr) -> Result<Self> {
        let listener = tokio::net::TcpListener::bind(address).await?;
        let online = Arc::new(AtomicBool::new(true));
        let ingress_calls = Arc::new(AtomicUsize::new(0));
        let count = ingress_calls.clone();
        let layer = tower::ServiceBuilder::new().map_request(
            move |request: http::Request<tonic::body::BoxBody>| {
                if request.uri().path().contains("ChannelControl") {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                request
            },
        );
        let task = tokio::spawn(
            tonic::transport::Server::builder()
                .layer(layer)
                .add_service(HealthControlServer::new(Healthy {
                    online: online.clone(),
                }))
                .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)),
        );
        Ok(Self {
            online,
            ingress_calls,
            task,
        })
    }
}
impl Drop for MockService {
    fn drop(&mut self) {
        self.online.store(false, Ordering::SeqCst);
        self.task.abort();
    }
}
async fn get(address: String, path: &'static str) -> Result<(u16, String)> {
    tokio::task::spawn_blocking(move || {
        let mut stream =
            std::net::TcpStream::connect_timeout(&address.parse()?, Duration::from_millis(30))?;
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        stream.write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        let status = response
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .parse()?;
        let body = response
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_owned())
            .unwrap_or_default();
        Ok((status, body))
    })
    .await?
}
async fn wait_health(address: &str, status: u16, state: &str) -> Result<serde_json::Value> {
    for _ in 0..100 {
        if let Ok((actual, body)) = get(address.to_owned(), "/health").await {
            let value: serde_json::Value = serde_json::from_str(&body)?;
            if actual == status && value["service_connection_state"] == state {
                return Ok(value);
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    anyhow::bail!("live health did not reach expected status/state")
}

#[tokio::test]
async fn v024_t42_live_listeners_reconnect_and_release_ports() -> Result<()> {
    let credential = Credential::install();
    let mut config = config(&credential)?;
    let dir = tempfile::tempdir()?;
    let checkpoint = dir.path().join("must-not-create.cursor");
    config.email_poll.checkpoint_path = Some(checkpoint.to_string_lossy().into_owned());
    let health = config.health.listen_addr.clone();
    let webhook = config.feishu_webhook.listen_addr.clone();
    let service_address: SocketAddr = config
        .service
        .grpc_endpoint
        .strip_prefix("http://")
        .unwrap()
        .parse()?;
    let (stop, stopped) = oneshot::channel();
    let runtime = tokio::spawn(run_channeld_runtime(config.clone(), async {
        let _ = stopped.await;
    }));
    let before = wait_health(&health, 503, "backing_off").await?;
    assert_eq!(before["poll_state"], "disabled");
    let service = MockService::start(service_address).await?;
    let live = wait_health(&health, 200, "connected").await?;
    assert_eq!(live["listener_state"], "running");
    assert_eq!(get(webhook.clone(), "/webhook/feishu").await?.0, 405);
    assert!(!serde_json::to_string(&live)?.contains("t42-local-fixture-credential"));
    service.online.store(false, Ordering::SeqCst);
    wait_health(&health, 503, "backing_off").await?;
    service.online.store(true, Ordering::SeqCst);
    wait_health(&health, 200, "connected").await?;
    assert_eq!(
        service.ingress_calls.load(Ordering::SeqCst),
        0,
        "serve must not submit pilot fixture mail"
    );
    assert!(!checkpoint.exists());
    stop.send(()).unwrap();
    let final_state = tokio::time::timeout(Duration::from_secs(1), runtime).await???;
    assert!(final_state.shutdown_requested);
    tokio::net::TcpListener::bind(&health).await?;
    tokio::net::TcpListener::bind(&webhook).await?;
    // Enabled mail has no live backend: expose unavailability, never pilot data.
    config.feishu_webhook.enabled = false;
    config.email_poll.enabled = true;
    config.email_poll.interval_ms = 20;
    let (stop, stopped) = oneshot::channel();
    let mail_runtime = tokio::spawn(run_channeld_runtime(config, async {
        let _ = stopped.await;
    }));
    let mail = wait_health(&health, 503, "disabled").await?;
    assert_eq!(mail["poll_state"], "unavailable");
    assert_eq!(
        mail["last_error_reason_code"],
        "channeld.email_poll.backend_unavailable"
    );
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(service.ingress_calls.load(Ordering::SeqCst), 0);
    assert!(!checkpoint.exists());
    tokio::net::TcpListener::bind(&webhook).await?;
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(1), mail_runtime).await???;
    tokio::net::TcpListener::bind(&health).await?;
    Ok(())
}

#[test]
fn v024_t42_config_rejects_credential_bearing_service_endpoints() {
    for endpoint in [
        "http://user:private@localhost:50051",
        "http://localhost:50051/?token=private",
        "http://localhost:50051/#private",
    ] {
        let mut config = ChanneldConfig::default();
        config.service.grpc_endpoint = endpoint.into();
        assert!(
            config.validate().is_err(),
            "health must not echo credentials from a configured URL"
        );
    }
}
