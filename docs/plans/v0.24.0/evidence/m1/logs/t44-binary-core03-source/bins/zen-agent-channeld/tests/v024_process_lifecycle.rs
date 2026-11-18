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

#[path = "support/process.rs"]
mod owned_process;

// A protocol fixture, deliberately separate from real service persistence.
#[derive(Clone)]
struct BridgeStub {
    requests: Arc<std::sync::Mutex<Vec<zen_agent_proto::control::ForwardFeishuCallbackRequest>>>,
    blocked: Arc<AtomicBool>,
    wrong_metadata: Arc<AtomicUsize>,
    other_ingress: Arc<AtomicUsize>,
}
impl tonic::server::NamedService for BridgeStub {
    const NAME: &'static str = "zenagent.control.v1.ChannelControl";
}
impl<B> tower::Service<http::Request<B>> for BridgeStub
where
    B: tonic::codegen::Body + Send + 'static,
    B::Error: Into<tonic::codegen::StdError> + Send + 'static,
{
    type Response = http::Response<tonic::body::BoxBody>;
    type Error = std::convert::Infallible;
    type Future = tonic::codegen::BoxFuture<Self::Response, Self::Error>;
    fn poll_ready(
        &mut self,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn call(&mut self, request: http::Request<B>) -> Self::Future {
        use zen_agent_proto::control::{ForwardFeishuCallbackReply, ForwardFeishuCallbackRequest};
        #[derive(Clone)]
        struct Forward(BridgeStub);
        impl tonic::server::UnaryService<ForwardFeishuCallbackRequest> for Forward {
            type Response = ForwardFeishuCallbackReply;
            type Future = tonic::codegen::BoxFuture<tonic::Response<Self::Response>, tonic::Status>;
            fn call(
                &mut self,
                request: tonic::Request<ForwardFeishuCallbackRequest>,
            ) -> Self::Future {
                let state = self.0.clone();
                Box::pin(async move {
                    let values: Vec<_> = request
                        .metadata()
                        .get_all("x-zen-channel-bridge")
                        .iter()
                        .collect();
                    if values.len() != 1
                        || values[0].to_str().ok()
                            != Some("t42-local-fixture-credential-at-least-32-bytes")
                    {
                        state.wrong_metadata.fetch_add(1, Ordering::SeqCst);
                        return Err(tonic::Status::unauthenticated(
                            "fixture bridge credential required",
                        ));
                    }
                    state.requests.lock().unwrap().push(request.into_inner());
                    if state.blocked.load(Ordering::SeqCst) {
                        std::future::pending::<()>().await;
                    }
                    Ok(tonic::Response::new(ForwardFeishuCallbackReply {
                        http_status: 200,
                        response_body: br#"{"fixture_forwarded":true}"#.to_vec(),
                        ..Default::default()
                    }))
                })
            }
        }
        let state = self.clone();
        Box::pin(async move {
            if request.uri().path() != "/zenagent.control.v1.ChannelControl/ForwardFeishuCallback" {
                state.other_ingress.fetch_add(1, Ordering::SeqCst);
                return Ok(http::Response::builder()
                    .status(200)
                    .header("grpc-status", "12")
                    .body(tonic::body::empty_body())
                    .unwrap());
            }
            Ok(
                tonic::server::Grpc::new(tonic::codec::ProstCodec::default())
                    .unary(Forward(state), request)
                    .await,
            )
        })
    }
}
struct ProtocolServer {
    stop: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<Result<(), tonic::transport::Error>>>,
}
impl ProtocolServer {
    async fn start(address: &str, bridge: BridgeStub) -> Result<Self> {
        let listener = tokio::net::TcpListener::bind(address).await?;
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(HealthControlServer::new(Healthy {
                    online: Arc::new(AtomicBool::new(true)),
                }))
                .add_service(bridge)
                .serve_with_incoming_shutdown(
                    tokio_stream::wrappers::TcpListenerStream::new(listener),
                    async {
                        let _ = stopped.await;
                    },
                ),
        );
        Ok(Self {
            stop: Some(stop),
            task: Some(task),
        })
    }
    async fn close(&mut self) -> Result<()> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            tokio::time::timeout(Duration::from_secs(5), task).await???;
        }
        Ok(())
    }
}
impl Drop for ProtocolServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

#[tokio::test]
async fn v024_t44_binary_reconnect_delivery_and_shutdown() -> Result<()> {
    use owned_process::*;
    let dir = tempfile::tempdir()?;
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_zen-agent-channeld"));
    let service = address()?;
    let health = address()?;
    let webhook = address()?;
    let credential = Credential::install();
    let config = dir.path().join("daemon.toml");
    write_config(
        &config,
        &format!("http://{service}"),
        &health,
        &webhook,
        &format!("env:{}", credential.0),
        false,
    )?;
    let checked = check_config(exe, &config).await?;
    assert_eq!(checked["feishu_webhook_enabled"], true);
    assert!(!checked.to_string().contains("t42-local-fixture-credential"));
    let mut process = Process::start(exe, &config, &dir.path().join("bridge"))?;
    process.health(&health, 503, "backing_off").await?;
    let bridge = BridgeStub {
        requests: Default::default(),
        blocked: Arc::new(AtomicBool::new(false)),
        wrong_metadata: Arc::new(AtomicUsize::new(0)),
        other_ingress: Arc::new(AtomicUsize::new(0)),
    };
    let mut server = ProtocolServer::start(&service, bridge.clone()).await?;
    process.health(&health, 200, "connected").await?;
    let post = || {
        http()
            .unwrap()
            .post(format!("http://{webhook}/webhook/feishu"))
            .header("x-lark-request-timestamp", "1770000000")
            .header("x-lark-request-nonce", "t44-nonce")
            .header("x-lark-signature", "t44-signature")
            .body("t44-synthetic-payload")
    };
    let before = time::OffsetDateTime::now_utc();
    assert_eq!(post().send().await?.status(), 200);
    let after = time::OffsetDateTime::now_utc();
    {
        let requests = bridge.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request.body, b"t44-synthetic-payload");
        assert_eq!(request.x_lark_request_nonce, "t44-nonce");
        assert_eq!(request.x_lark_signature, "t44-signature");
        let received = time::OffsetDateTime::parse(
            &request.received_at_rfc3339,
            &time::format_description::well_known::Rfc3339,
        )?;
        assert!(before <= received && received <= after);
    }
    server.close().await?;
    process.health(&health, 503, "backing_off").await?;
    assert_eq!(post().send().await?.status(), 503);
    assert_eq!(bridge.requests.lock().unwrap().len(), 1);
    let mut server = ProtocolServer::start(&service, bridge.clone()).await?;
    process.health(&health, 200, "connected").await?;
    assert_eq!(post().send().await?.status(), 200);
    assert_eq!(bridge.requests.lock().unwrap().len(), 2);
    // Native stop while a real HTTP→gRPC call is waiting for its request budget.
    bridge.blocked.store(true, Ordering::SeqCst);
    let request = tokio::spawn(post().send());
    tokio::time::timeout(Duration::from_secs(5), async {
        while bridge.requests.lock().unwrap().len() < 3 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    process.stop("INT").await?;
    assert!(request.await?.map(|r| r.status() == 503).unwrap_or(true));
    tokio::net::TcpListener::bind(&health).await?;
    tokio::net::TcpListener::bind(&webhook).await?;
    assert_eq!(bridge.wrong_metadata.load(Ordering::SeqCst), 0);
    assert_eq!(bridge.other_ingress.load(Ordering::SeqCst), 0);
    for forbidden in [
        "t42-local-fixture-credential",
        "t44-synthetic-payload",
        "t44-signature",
    ] {
        assert!(!process.logs().contains(forbidden));
    }
    write_config(
        &config,
        &format!("http://{service}"),
        &health,
        &webhook,
        &format!("env:{}", credential.0),
        true,
    )?;
    let mut mail = Process::start(exe, &config, &dir.path().join("mail"))?;
    let snapshot = mail.health(&health, 503, "disabled").await?;
    assert_eq!(snapshot["poll_state"], "unavailable");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!config.with_extension("cursor").exists());
    tokio::net::TcpListener::bind(&webhook).await?;
    mail.stop(if cfg!(unix) { "TERM" } else { "INT" }).await?;
    tokio::net::TcpListener::bind(&health).await?;
    assert_eq!(bridge.other_ingress.load(Ordering::SeqCst), 0);
    server.close().await?;
    println!("T44 binary checks: metadata, payload, arrival, outage, reconnect, in-flight stop, no mail fixture, ports released");
    Ok(())
}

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
