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

struct Server {
    _dir: tempfile::TempDir,
    endpoint: String,
    key: String,
    store: SqliteRuntimeStateStore,
    email: ChannelId,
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
