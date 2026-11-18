use anyhow::Result;
use std::sync::Arc;
use tokio::sync::oneshot;
use tonic::{metadata::MetadataMap, transport::Channel as GrpcChannel, Code, Request, Status};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_channeld::{client::ChanneldServiceClient, config::ServiceBridgeConfig};
use zen_agent_domain::*;
use zen_agent_ports::{ChannelStorePort, SessionListQuery, SessionStorePort};
use zen_agent_proto::control::{
    channel_control_client::ChannelControlClient, channel_control_server::ChannelControlServer,
    ForwardFeishuCallbackRequest, SubmitChannelIngressRequest, SubmitIngressRequest,
};

const FIRST: &str = "t41-bridge-original-credential-at-least-32-bytes";
const SECOND: &str = "t41-bridge-rotated-credential-at-least-32-bytes";

#[path = "../../zen-agent-channeld/tests/support/email_poll.rs"]
mod email_fixture;

async fn replay_client(server: &Server) -> Result<ChanneldServiceClient> {
    ChanneldServiceClient::connect(&ServiceBridgeConfig {
        grpc_endpoint: server.endpoint.clone(),
        channel_bridge_secret_ref: Some(format!("env:{}", server.key)),
        connect_timeout_ms: 1000,
        request_timeout_ms: 10_000,
    })
    .await
}

async fn bind_replay(server: &Server) -> Result<SessionId> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, StartSessionRequest,
    };
    let reply = SessionControlClient::connect(server.endpoint.clone())
        .await?
        .start_session(StartSessionRequest::default())
        .await?
        .into_inner();
    let session = SessionId(uuid::Uuid::parse_str(&reply.session_id)?);
    let now = time::OffsetDateTime::now_utc();
    let mut identity = ChannelIdentityBinding::new(
        uuid::Uuid::new_v4(),
        server.email.clone(),
        "sender@example.test",
        reply.workspace_id.clone(),
        now,
    );
    identity.state = ChannelIdentityBindingState::Active;
    server.store.upsert_identity_binding(identity).await?;
    let mut thread = ChannelThreadBinding::new(
        uuid::Uuid::new_v4(),
        server.email.clone(),
        "thread-partial-batch",
        session.clone(),
        reply.workspace_id,
        now,
    );
    thread.state = ChannelThreadBindingState::Active;
    server.store.upsert_thread_binding(thread).await?;
    Ok(session)
}

fn replay_request(id: &str) -> zen_agent_client::UnifiedIngressRequest {
    zen_agent_client::UnifiedIngressRequest {
        ingress_kind: zen_agent_client::IngressKind::Channel,
        adapter_id: "email.default".into(),
        external_message_id: Some(id.into()),
        external_thread_id: "thread-partial-batch".into(),
        external_user_id: Some("sender@example.test".into()),
        text: format!("body for {id}"),
        attachments_json: Some("[]".into()),
        skill_names: vec![],
    }
}

fn channel_reply(
    reply: zen_agent_client::UnifiedIngressSnapshot,
) -> zen_agent_client::ChannelIngressSubmitSnapshot {
    match reply.result {
        zen_agent_client::UnifiedIngressResult::Channel(r) => r,
        _ => panic!("channel ACK expected"),
    }
}

struct PartialSubmitter {
    client: ChanneldServiceClient,
    replies: Vec<zen_agent_client::ChannelIngressSubmitSnapshot>,
    fail_second: bool,
}
#[async_trait::async_trait]
impl zen_agent_channeld::email_poll::UnifiedIngressSubmitter for PartialSubmitter {
    async fn submit_ingress(
        &mut self,
        request: zen_agent_client::UnifiedIngressRequest,
    ) -> Result<zen_agent_client::UnifiedIngressSnapshot> {
        anyhow::ensure!(
            !(self.fail_second && request.external_message_id.as_deref() == Some("mail-2")),
            "injected pre-RPC failure"
        );
        let reply = self.client.submit_ingress(request).await?;
        self.replies.push(channel_reply(reply.clone()));
        Ok(reply)
    }
}

fn replay_config() -> zen_agent_channeld::config::EmailPollConfig {
    zen_agent_channeld::config::EmailPollConfig {
        enabled: true,
        adapter_id: "email.default".into(),
        interval_ms: 10,
        batch_limit: 2,
        checkpoint_path: None,
    }
}
fn replay_registry() -> email_fixture::TwoMessageRegistry {
    email_fixture::TwoMessageRegistry {
        delegate: zen_agent_channeld::registry::build_channeld_channel_registry(),
        transport: Arc::new(email_fixture::TwoMessageTransport),
    }
}

#[tokio::test]
async fn v024_t43_partial_batch_retry_is_effectively_once() -> Result<()> {
    use zen_agent_channeld::email_poll::{poll_email_once, EmailPollCheckpoint};
    use zen_agent_ports::TaskStorePort;
    let mut server = Server::start(false).await?;
    let session = bind_replay(&server).await?;
    let mut submitter = PartialSubmitter {
        client: replay_client(&server).await?,
        replies: vec![],
        fail_second: true,
    };
    let mut checkpoint = EmailPollCheckpoint::default();
    assert!(poll_email_once(
        &replay_config(),
        &replay_registry(),
        &mut checkpoint,
        &mut submitter
    )
    .await
    .is_err());
    assert_eq!(checkpoint.cursor, None);
    let first_task = submitter.replies[0].task_id.clone();
    assert!(!first_task.is_empty());
    assert_eq!(server.store.list_tasks().await?.len(), 1);
    let first_event = server
        .store
        .get_ingress_event_by_external_message_id(&server.email, "mail-1")
        .await?
        .unwrap();
    let later = channel_reply(
        submitter
            .client
            .submit_ingress(replay_request("later"))
            .await?,
    );
    assert_ne!(first_task, later.task_id);
    submitter.fail_second = false;
    poll_email_once(
        &replay_config(),
        &replay_registry(),
        &mut checkpoint,
        &mut submitter,
    )
    .await?;
    assert!(submitter.replies[1].duplicate_ingress);
    assert_eq!(
        submitter.replies[1].task_id, first_task,
        "duplicate receipt must identify the original task, never the latest task"
    );
    assert_eq!(checkpoint.cursor.as_deref(), Some("mail-3"));
    assert_eq!(server.store.list_tasks().await?.len(), 3);
    assert_eq!(server.store.list_delivery_attempts(100).await?.len(), 3);
    assert_eq!(
        server
            .store
            .get_ingress_event_by_external_message_id(&server.email, "mail-1")
            .await?
            .unwrap()
            .ingress_event_id,
        first_event.ingress_event_id
    );

    // A separate adapter is an independent provider namespace.
    let now = time::OffsetDateTime::now_utc();
    let mut other = Channel::new(
        ChannelId(uuid::Uuid::new_v4()),
        ChannelKind::Email,
        "email.secondary",
        ChannelRiskClass::AsyncPersonal,
        vec![ChannelCapability::InboundText],
        now,
    );
    other.state = ChannelState::Enabled;
    let other = server.store.upsert_channel(other).await?;
    let mut identity = server
        .store
        .get_identity_binding(&server.email, "sender@example.test")
        .await?
        .unwrap();
    identity.channel_id = other.channel_id.clone();
    identity.identity_binding_id = ChannelIdentityBindingId(uuid::Uuid::new_v4());
    server.store.upsert_identity_binding(identity).await?;
    let mut thread = server
        .store
        .get_thread_binding(&server.email, "thread-partial-batch")
        .await?
        .unwrap();
    thread.channel_id = other.channel_id.clone();
    thread.thread_binding_id = ChannelThreadBindingId(uuid::Uuid::new_v4());
    server.store.upsert_thread_binding(thread).await?;
    let mut request = replay_request("mail-1");
    request.adapter_id = "email.secondary".into();
    let independent = channel_reply(submitter.client.submit_ingress(request).await?);
    assert!(!independent.duplicate_ingress);
    assert_ne!(first_task, independent.task_id);
    assert_eq!(independent.session_id, session.0.to_string());
    assert_eq!(server.store.list_tasks().await?.len(), 4);
    assert_eq!(server.store.list_delivery_attempts(100).await?.len(), 4);
    let mut changed = replay_request("mail-1");
    changed.external_user_id = Some("foreign-user".into());
    assert!(
        submitter.client.submit_ingress(changed).await.is_err(),
        "conflicting scope must not disclose an existing task receipt"
    );
    let rebound = bind_replay(&server).await?;
    assert_ne!(rebound, session);
    assert!(
        submitter
            .client
            .submit_ingress(replay_request("mail-1"))
            .await
            .is_err(),
        "a re-bound thread must not recover another session's task"
    );
    assert_eq!(server.store.list_tasks().await?.len(), 4);
    server.close().await
}

#[tokio::test]
async fn v024_t43_checkpoint_failure_service_restart_replays_without_effects() -> Result<()> {
    use zen_agent_channeld::email_poll::{load_checkpoint, run_email_poll_loop};
    use zen_agent_ports::TaskStorePort;
    let mut server = Server::start(false).await?;
    bind_replay(&server).await?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("missing").join("cursor");
    let mut config = replay_config();
    config.checkpoint_path = Some(path.to_string_lossy().into_owned());
    let result = run_email_poll_loop(
        config.clone(),
        replay_registry(),
        replay_client(&server).await?,
        std::future::pending(),
    )
    .await;
    assert!(result.is_err());
    assert!(!path.exists());
    let original: std::collections::BTreeSet<_> = server
        .store
        .list_tasks()
        .await?
        .into_iter()
        .map(|t| t.task_id.0)
        .collect();
    assert_eq!(original.len(), 2);
    server.restart_local().await?;
    std::fs::create_dir(path.parent().unwrap())?;
    let shutdown = async {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !path.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("checkpoint must eventually commit");
    };
    run_email_poll_loop(
        config,
        replay_registry(),
        replay_client(&server).await?,
        shutdown,
    )
    .await?;
    assert_eq!(
        load_checkpoint(path.to_str())?.cursor.as_deref(),
        Some("mail-3")
    );
    assert_eq!(
        server
            .store
            .list_tasks()
            .await?
            .into_iter()
            .map(|t| t.task_id.0)
            .collect::<std::collections::BTreeSet<_>>(),
        original
    );
    assert_eq!(server.store.list_delivery_attempts(100).await?.len(), 2);
    server.close().await
}

#[tokio::test]
async fn v024_t43_claim_without_execution_evidence_requires_recovery() -> Result<()> {
    use zen_agent_ports::TaskStorePort;
    let mut server = Server::start(false).await?;
    bind_replay(&server).await?;
    let now = time::OffsetDateTime::now_utc();
    let event = IngressEvent::received_text(
        uuid::Uuid::new_v4(),
        server.email.clone(),
        "uncertain",
        "thread-partial-batch",
        "sender@example.test",
        "body for uncertain",
        now,
    );
    let canonical = server.store.record_ingress_event(event.clone()).await?;
    let mut proposed = event;
    proposed.ingress_event_id = IngressEventId(uuid::Uuid::new_v4());
    let repeated = server.store.record_ingress_event(proposed).await?;
    assert_eq!(
        repeated.ingress_event_id, canonical.ingress_event_id,
        "storage must return the persisted claim"
    );
    let result = replay_client(&server)
        .await?
        .submit_ingress(replay_request("uncertain"))
        .await;
    assert!(
        result.is_err(),
        "unproven execution must not be acknowledged or executed again"
    );
    assert_eq!(server.store.list_tasks().await?.len(), 0);
    assert_eq!(server.store.list_delivery_attempts(100).await?.len(), 0);
    // A normalization diagnostic alone is not evidence of task creation.
    use sha2::{Digest, Sha256};
    let payload_hash = format!("sha256:{:x}", Sha256::digest(b"email.default\nuncertain\nthread-partial-batch\nsender@example.test\nbody for uncertain\n[]"));
    server
        .store
        .record_ingress_diagnostic(ChannelIngressDiagnostic::new(
            ChannelIngressDiagnosticId(uuid::Uuid::new_v4()),
            server.email.clone(),
            "uncertain",
            "thread-partial-batch",
            "sender@example.test",
            "",
            payload_hash,
            now,
            now,
        ))
        .await?;
    let error = replay_client(&server)
        .await?
        .submit_ingress(replay_request("uncertain"))
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("recovery_required"));
    assert_eq!(server.store.list_tasks().await?.len(), 0);
    server.close().await
}

struct Server {
    _dir: tempfile::TempDir,
    endpoint: String,
    key: String,
    store: SqliteRuntimeStateStore,
    email: ChannelId,
    config: zen_agent_service::config::ResolvedServiceConfig,
    stop: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<Result<(), tonic::transport::Error>>>,
}
impl Server {
    async fn start(team: bool) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
        let mut config = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir),
        )?;
        let key = format!("T41_RPC_{}", uuid::Uuid::new_v4().simple());
        std::env::set_var(&key, FIRST);
        config.auth.as_mut().unwrap().channel_bridge_secret_ref = format!("env:{key}");
        config.scheduler.enabled = false;
        config.channel_delivery_ticker_enabled = false;
        let mut grpc = zen_agent_service::grpc::ControlPlaneGrpc::new(&config).await?;
        let store = grpc.retrieval_store_for_test();
        let mut channel = Channel::new(
            ChannelId(uuid::Uuid::new_v4()),
            ChannelKind::Email,
            "email.default",
            ChannelRiskClass::AsyncPersonal,
            vec![ChannelCapability::InboundText],
            time::OffsetDateTime::now_utc(),
        );
        channel.state = ChannelState::Enabled;
        let email = store.upsert_channel(channel).await?.channel_id;
        let mut feishu = Channel::new(
            ChannelId(uuid::Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.default",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::InboundText],
            time::OffsetDateTime::now_utc(),
        );
        feishu.state = ChannelState::Enabled;
        store.upsert_channel(feishu).await?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let mut ingress =
            zen_agent_service::team_auth::TeamIngress::from_config(&config, store.clone()).await?;
        if team {
            let shared = Arc::new(store.clone());
            let auth = Arc::new(
                zen_agent_app::team_auth::TeamAuthService::new(shared.clone(), shared, None)
                    .await?,
            );
            ingress = zen_agent_service::team_auth::TeamIngress::new(
                auth,
                "https://bridge.example",
                Some(format!("env:{key}")),
            )?
            .with_grpc_authority(address.to_string());
        }
        grpc = grpc.with_team_ingress(ingress.clone());
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(
            tonic::transport::Server::builder()
                .layer(zen_agent_service::team_auth::TeamGrpcLayer(ingress))
                .add_service(
                    zen_agent_proto::control::session_control_server::SessionControlServer::new(
                        grpc.clone(),
                    ),
                )
                .add_service(ChannelControlServer::new(grpc))
                .serve_with_incoming_shutdown(
                    tokio_stream::wrappers::TcpListenerStream::new(listener),
                    async {
                        let _ = stopped.await;
                    },
                ),
        );
        Ok(Self {
            _dir: dir,
            endpoint: format!("http://{address}"),
            key,
            store,
            email,
            config,
            stop: Some(stop),
            task: Some(task),
        })
    }
    async fn close(&mut self) -> Result<()> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            task.await??;
        }
        Ok(())
    }

    async fn restart_local(&mut self) -> Result<()> {
        self.close().await?;
        let grpc = zen_agent_service::grpc::ControlPlaneGrpc::new(&self.config).await?;
        self.store = grpc.retrieval_store_for_test();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        self.endpoint = format!("http://{}", listener.local_addr()?);
        let (stop, stopped) = oneshot::channel();
        self.stop = Some(stop);
        self.task = Some(tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(ChannelControlServer::new(grpc))
                .serve_with_incoming_shutdown(
                    tokio_stream::wrappers::TcpListenerStream::new(listener),
                    async {
                        let _ = stopped.await;
                    },
                ),
        ));
        Ok(())
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        std::env::remove_var(&self.key);
    }
}

fn metadata(value: Option<&str>, duplicate: bool) -> MetadataMap {
    let mut metadata = MetadataMap::new();
    if let Some(value) = value {
        metadata.append("x-zen-channel-bridge", value.parse().unwrap());
        if duplicate {
            metadata.append("x-zen-channel-bridge", value.parse().unwrap());
        }
    }
    metadata
}
fn forward() -> ForwardFeishuCallbackRequest {
    ForwardFeishuCallbackRequest {
        adapter_id: "feishu.default".into(),
        body: vec![
            b' ';
            zen_agent_service::feishu_callback_bridge::MAX_FORWARD_FEISHU_CALLBACK_BODY_BYTES
                + 1
        ],
        ..Default::default()
    }
}
fn ingress(id: &str) -> SubmitIngressRequest {
    SubmitIngressRequest {
        ingress_kind: "channel".into(),
        adapter_id: "email.default".into(),
        external_message_id: Some(id.into()),
        external_thread_id: "thread".into(),
        external_user_id: Some("external-user".into()),
        text: "synthetic bridge input".into(),
        ..Default::default()
    }
}
fn channel_ingress(id: &str) -> SubmitChannelIngressRequest {
    SubmitChannelIngressRequest {
        adapter_id: "email.default".into(),
        external_message_id: id.into(),
        external_thread_id: "thread".into(),
        external_user_id: "external-user".into(),
        text: "synthetic bridge input".into(),
        ..Default::default()
    }
}
async fn invoke(
    client: &mut ChannelControlClient<GrpcChannel>,
    rpc: &str,
    id: &str,
    meta: MetadataMap,
) -> Result<(), Status> {
    match rpc {
        "forward" => {
            let mut r = Request::new(forward());
            *r.metadata_mut() = meta;
            client.forward_feishu_callback(r).await.map(|_| ())
        }
        "unified" => {
            let mut r = Request::new(ingress(id));
            *r.metadata_mut() = meta;
            client.submit_ingress(r).await.map(|_| ())
        }
        _ => {
            let mut r = Request::new(channel_ingress(id));
            *r.metadata_mut() = meta;
            client.submit_channel_ingress(r).await.map(|_| ())
        }
    }
}

#[tokio::test]
async fn v024_t41_bridge_metadata_is_required_and_redacted() -> Result<()> {
    let mut server = Server::start(false).await?;
    let mut raw = ChannelControlClient::connect(server.endpoint.clone()).await?;
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for rpc in ["forward", "unified", "channel"] {
        for (case, value, duplicate) in [
            ("missing", None, false),
            ("wrong", Some(SECOND), false),
            ("duplicate", Some(FIRST), true),
        ] {
            let id = format!("denied-{rpc}-{case}");
            let result = invoke(&mut raw, rpc, &id, metadata(value, duplicate)).await;
            observed.push((rpc, case, result.as_ref().err().map(Status::code)));
            expected.push((rpc, case, Some(Code::Unauthenticated)));
            if let Err(status) = result {
                assert!(!status.to_string().contains(FIRST));
            }
        }
    }
    assert_eq!(
        observed, expected,
        "every bridge method requires exactly one credential"
    );
    assert!(server
        .store
        .list_sessions(SessionListQuery {
            limit: 100,
            status_filter: None
        })
        .await?
        .is_empty());
    for rpc in ["unified", "channel"] {
        for case in ["missing", "wrong", "duplicate"] {
            assert!(server
                .store
                .get_latest_ingress_diagnostic(&server.email, &format!("denied-{rpc}-{case}"))
                .await?
                .is_none());
        }
    }
    let config = ServiceBridgeConfig {
        grpc_endpoint: server.endpoint.clone(),
        connect_timeout_ms: 1000,
        request_timeout_ms: 5000,
        channel_bridge_secret_ref: Some(format!("env:{}", server.key)),
    };
    let mut client = ChanneldServiceClient::connect(&config).await?;
    assert!(!format!("{client:?}").contains(FIRST));
    for (round, secret) in [("first", FIRST), ("rotated", SECOND)] {
        std::env::set_var(&server.key, secret);
        if round == "rotated" {
            for rpc in ["forward", "unified", "channel"] {
                assert_eq!(
                    invoke(
                        &mut raw,
                        rpc,
                        "old-credential",
                        metadata(Some(FIRST), false)
                    )
                    .await
                    .unwrap_err()
                    .code(),
                    Code::Unauthenticated
                );
            }
        }
        assert_eq!(
            client.forward_feishu_callback(forward()).await?.http_status,
            413
        );
        let request = ingress(&format!("{round}-unified"));
        client
            .submit_ingress(zen_agent_client::UnifiedIngressRequest {
                ingress_kind: zen_agent_client::IngressKind::Channel,
                adapter_id: request.adapter_id,
                external_message_id: request.external_message_id,
                external_thread_id: request.external_thread_id,
                external_user_id: request.external_user_id,
                text: request.text,
                attachments_json: None,
                skill_names: vec![],
            })
            .await?;
        client
            .submit_channel_ingress(channel_ingress(&format!("{round}-channel")))
            .await?;
        for rpc in ["unified", "channel"] {
            assert!(
                server
                    .store
                    .get_latest_ingress_diagnostic(&server.email, &format!("{round}-{rpc}"))
                    .await?
                    .is_some(),
                "real accepted ingress must persist"
            );
        }
    }
    let summary = zen_agent_channeld::client::classify_bridge_error(&anyhow::anyhow!("{FIRST}"));
    assert!(!serde_json::to_string(&summary)?.contains(FIRST));
    // Local user traffic without bridge credentials keeps its gateway contract.
    let gateway = raw
        .submit_ingress(SubmitIngressRequest {
            ingress_kind: "gateway".into(),
            adapter_id: "gateway.loopback".into(),
            external_thread_id: "local-user-thread".into(),
            text: "synthetic local user gateway".into(),
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(gateway.ingress_kind, "gateway");
    server.close().await
}

#[tokio::test]
async fn v024_t41_bridge_cannot_submit_gateway_or_forge_team_owner() -> Result<()> {
    let mut server = Server::start(true).await?;
    let mut client = ChannelControlClient::connect(server.endpoint.clone()).await?;
    let mut request = Request::new(SubmitIngressRequest {
        ingress_kind: "gateway".into(),
        adapter_id: "gateway.loopback".into(),
        external_thread_id: "forged-team-thread".into(),
        text: "must not create local session".into(),
        ..Default::default()
    });
    *request.metadata_mut() = metadata(Some(FIRST), false);
    assert_eq!(
        client.submit_ingress(request).await.unwrap_err().code(),
        Code::PermissionDenied
    );
    for (rpc, adapter) in [
        ("unified", "email.default"),
        ("channel", "email.default"),
        ("unified", "feishu.default"),
        ("channel", "gateway.loopback"),
    ] {
        let id = format!("forged-{rpc}-{adapter}");
        let status = if rpc == "unified" {
            let mut data = ingress(&id);
            data.adapter_id = adapter.into();
            data.external_user_id = Some(uuid::Uuid::new_v4().to_string());
            let mut request = Request::new(data);
            *request.metadata_mut() = metadata(Some(FIRST), false);
            client.submit_ingress(request).await.unwrap_err()
        } else {
            let mut data = channel_ingress(&id);
            data.adapter_id = adapter.into();
            data.external_user_id = uuid::Uuid::new_v4().to_string();
            let mut request = Request::new(data);
            *request.metadata_mut() = metadata(Some(FIRST), false);
            client.submit_channel_ingress(request).await.unwrap_err()
        };
        assert_eq!(status.code(), Code::PermissionDenied);
        assert!(!status.message().contains(FIRST));
        assert!(server
            .store
            .get_latest_ingress_diagnostic(&server.email, &id)
            .await?
            .is_none());
    }
    // Team without a verified provider profile must never enter local callback logic.
    let mut request = Request::new(forward());
    *request.metadata_mut() = metadata(Some(FIRST), false);
    assert_eq!(
        client
            .forward_feishu_callback(request)
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied
    );
    assert!(server
        .store
        .list_sessions(SessionListQuery {
            limit: 100,
            status_filter: None
        })
        .await?
        .is_empty());
    server.close().await
}
