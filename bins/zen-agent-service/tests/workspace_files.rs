use anyhow::Result;
use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    Router,
};
use http::{Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    team_auth::{LoginPoll, TeamAuthService},
    workspace::WorkspaceService,
};
use zen_agent_domain::{
    ActorContext, ExecutionOrigin, ExternalIdentity, OrgRole, TeamUser, UserId,
};
use zen_agent_ports::{IdentityProviderPort, TeamIdentityStorePort};

#[path = "../../../crates/zen-agent-app/tests/support/workspace_legacy.rs"]
mod workspace_legacy;

#[path = "../../../crates/zen-agent-app/tests/support/session_workspace.rs"]
#[allow(dead_code)]
mod session_workspace;

#[tokio::test]
async fn grpc_start_uses_shared_preparation_and_can_retry() -> Result<()> {
    use std::sync::atomic::Ordering;
    use zen_agent_ports::{SessionListQuery, SessionStorePort, SessionWorkspaceStorePort};
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, session_control_server::SessionControlServer,
        StartSessionRequest,
    };
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let grpc = zen_agent_service::grpc::ControlPlaneGrpc::new(&config).await?;
    let store = Arc::new(grpc.retrieval_store_for_test());
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "A".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
    let auth = Arc::new(
        TeamAuthService::new(store.clone(), store.clone(), Some(Arc::new(Provider))).await?,
    );
    let identity = ExternalIdentity::feishu("app", "tenant", "A")?;
    store
        .link_identity(
            &user.user_id,
            identity.provider(),
            identity.external_user_id(),
        )
        .await?;
    let start = auth.start("cli", "T2").await?;
    let browser = auth.browser_binding()?;
    let url = auth
        .begin_oauth(&start.user_code, &browser.csrf, &browser.cookie)
        .await?;
    auth.callback(url.split("state=").nth(1).unwrap(), &browser.cookie, "A")
        .await?;
    let LoginPoll::Token { token, .. } = auth.poll(&start.device_secret).await? else {
        panic!("token")
    };
    let containers = Arc::new(session_workspace::FakeContainer::default());
    containers.unavailable.store(true, Ordering::SeqCst);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let ingress =
        zen_agent_service::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
            .with_workspace_files(store.clone(), config.workspace_root.clone())?
            .with_session_containers(containers.clone())?
            .with_grpc_authority(address.to_string());
    let grpc = grpc.with_team_ingress(ingress.clone());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(
        tonic::transport::Server::builder()
            .layer(zen_agent_service::team_auth::TeamGrpcLayer(ingress))
            .add_service(SessionControlServer::new(grpc))
            .serve_with_incoming_shutdown(
                tokio_stream::wrappers::TcpListenerStream::new(listener),
                async {
                    let _ = stopped.await;
                },
            ),
    );
    let mut client = SessionControlClient::connect(format!("http://{address}")).await?;
    let request = || {
        let mut request = tonic::Request::new(StartSessionRequest::default());
        request
            .metadata_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        request
    };
    assert!(client.start_session(request()).await.is_err());
    let sessions = store
        .list_sessions_for_owner(
            &user.user_id,
            SessionListQuery {
                limit: 10,
                status_filter: None,
            },
            None,
        )
        .await?;
    assert_eq!(sessions.len(), 1);
    let session = &sessions[0];
    assert_eq!(
        store
            .session_workspace(&user.user_id, &session.session_id)
            .await?
            .unwrap()
            .state,
        "Failed"
    );
    let files = WorkspaceService::new(store.clone(), config.workspace_root.clone())?
        .with_session_containers(containers.clone());
    assert!(files
        .prepare_session(&actor, &session.session_id, &[])
        .await
        .is_err());
    containers.unavailable.store(false, Ordering::SeqCst);
    files
        .prepare_session(&actor, &session.session_id, &[])
        .await?;
    assert_eq!(
        store
            .session_workspace(&user.user_id, &session.session_id)
            .await?
            .unwrap()
            .state,
        "Ready"
    );
    let next = client.start_session(request()).await?.into_inner();
    let next_id = zen_agent_domain::SessionId(uuid::Uuid::parse_str(&next.session_id)?);
    assert_eq!(
        store
            .session_workspace(&user.user_id, &next_id)
            .await?
            .unwrap()
            .state,
        "Ready"
    );
    let _ = stop.send(());
    server.await??;
    Ok(())
}

struct Provider;
#[async_trait]
impl IdentityProviderPort for Provider {
    fn authorization_url(&self, state: &str) -> Result<String> {
        Ok(format!("https://identity.example/?state={state}"))
    }
    async fn exchange_code(&self, code: &str) -> Result<ExternalIdentity> {
        ExternalIdentity::feishu("app", "tenant", code)
    }
}

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    bytes: Vec<u8>,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "zen.example")
        .header("content-length", bytes.len());
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if method == "POST" && path.ends_with("/sessions") {
        request = request.header("content-type", "application/json");
    }
    app.clone()
        .oneshot(request.body(Body::from(bytes)).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn workspace_http_is_authenticated_owned_and_versioned() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("state.db").display()).replace('\\', "/");
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let auth = Arc::new(
        TeamAuthService::new(store.clone(), store.clone(), Some(Arc::new(Provider))).await?,
    );
    let containers = workspace_containers()?;
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(containers.clone());
    let mut tokens = Vec::new();
    let mut workspace_id = String::new();
    let mut actor_a = None;
    for name in ["A", "B"] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        store.create_user(&user).await?;
        let identity = ExternalIdentity::feishu("app", "tenant", name)?;
        store
            .link_identity(
                &user.user_id,
                identity.provider(),
                identity.external_user_id(),
            )
            .await?;
        if name == "A" {
            actor_a = Some(ActorContext::from_verified(
                &user,
                ExecutionOrigin::RemoteHttp,
            ));
            workspace_id = service
                .ensure_default(&ActorContext::from_verified(
                    &user,
                    ExecutionOrigin::RemoteHttp,
                ))
                .await?
                .workspace_id
                .0;
        }
        let start = auth.start("cli", name).await?;
        let browser = auth.browser_binding()?;
        let authorization = auth
            .begin_oauth(&start.user_code, &browser.csrf, &browser.cookie)
            .await?;
        auth.callback(
            authorization.split("state=").nth(1).unwrap(),
            &browser.cookie,
            name,
        )
        .await?;
        let LoginPoll::Token { token, .. } = auth.poll(&start.device_secret).await? else {
            panic!("missing token")
        };
        tokens.push(token);
    }
    let session = service
        .create_session(actor_a.as_ref().unwrap(), None, None)
        .await?;
    let (access, legacy_pool, legacy_record, legacy_bundle) = workspace_legacy::seed(
        &temp.path().join("access.db"),
        &session.session_id.0.to_string(),
    )
    .await?;
    let access = Arc::new(access);
    let app = zen_agent_service::team_auth::router(
        zen_agent_service::team_auth::TeamIngress::new(auth.clone(), "https://zen.example", None)?
            .with_resources(store.clone(), access.clone())
            .with_workspace_files(store.clone(), temp.path().join("users"))?
            .with_session_containers(containers.clone())?,
    );
    let legacy_path = format!(
        "/api/v1/team/document_exports/{}/pdf",
        legacy_record.export_id
    );
    assert_eq!(
        request(&app, "GET", &legacy_path, Some(&tokens[0]), vec![])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    access.backfill_team_ownership(&store).await?;
    let migrated = request(&app, "GET", &legacy_path, Some(&tokens[0]), vec![]).await;
    assert_eq!(migrated.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(migrated.into_body(), 65536).await?.as_ref(),
        legacy_bundle.pdf().as_slice()
    );
    sqlx::query("DELETE FROM document_export_blobs")
        .execute(&legacy_pool)
        .await?;
    let retained = request(&app, "GET", &legacy_path, Some(&tokens[0]), vec![]).await;
    assert_eq!(retained.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(retained.into_body(), 65536).await?.as_ref(),
        legacy_bundle.pdf().as_slice()
    );
    assert_eq!(
        request(&app, "GET", &legacy_path, Some(&tokens[1]), vec![])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let path = format!("/api/v1/workspaces/{workspace_id}/files");
    assert_eq!(
        request(&app, "GET", &path, None, vec![]).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let bytes = vec![42; 16384];
    let response = request(
        &app,
        "POST",
        &format!("{path}?logical_path=report.bin"),
        Some(&tokens[0]),
        bytes.clone(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let meta: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await?)?;
    assert_eq!(meta["version"], 1);
    assert!(meta.get("blob_id").is_none());
    let file = meta["file_id"].as_str().unwrap();
    let content = format!("{path}/{file}/versions/1/content");
    let selected=serde_json::json!({"inputs":[{"kind":"workspace_file","file_id":file,"version":1,"target_path":"report.bin"}]}).to_string().into_bytes();
    let sessions = format!("/api/v1/workspaces/{workspace_id}/sessions");
    assert_eq!(
        request(&app, "POST", &sessions, Some(&tokens[1]), selected.clone())
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let created = request(&app, "POST", &sessions, Some(&tokens[0]), selected).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let created: serde_json::Value =
        serde_json::from_slice(&to_bytes(created.into_body(), 65536).await?)?;
    let sid = zen_agent_domain::SessionId(uuid::Uuid::parse_str(
        created["session_id"].as_str().unwrap(),
    )?);
    use zen_agent_ports::SessionStorePort;
    let record = store
        .get_session_for_owner(&actor_a.as_ref().unwrap().user_id(), &sid)
        .await?
        .unwrap();
    assert_eq!(
        std::fs::read(record.authorization_root.join("workspace/files/report.bin"))?,
        bytes
    );
    if std::env::var_os("ZEN_AGENT_SESSION_DOCKER_PROFILE").is_some() {
        let processed=service.execute_session_command(actor_a.as_ref().unwrap(),&sid,zen_agent_ports::SessionCommand {
            argv:vec!["/usr/local/bin/python3".into(),"-I".into(),"-c".into(),"from pathlib import Path; assert Path('files/report.bin').read_bytes()==bytes([42])*16384; Path('outputs/delivered.bin').write_bytes(b'result')".into()],
            cwd:"/workspace".into(),stdin:vec![],timeout_secs:15,max_output_bytes:4096,
        },Default::default()).await?;
        assert_eq!(processed.exit_code, 0);
    } else {
        std::fs::write(
            record
                .authorization_root
                .join("workspace/outputs/delivered.bin"),
            b"result",
        )?;
    }
    let artifact = service
        .deliver_artifact(actor_a.as_ref().unwrap(), &sid, "delivered.bin")
        .await?;
    let artifact_path = format!("/api/v1/artifacts/{}/content", artifact.artifact_id);
    assert_eq!(
        request(&app, "GET", &artifact_path, None, vec![])
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&app, "GET", &artifact_path, Some(&tokens[1]), vec![])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let delivered = request(&app, "GET", &artifact_path, Some(&tokens[0]), vec![]).await;
    assert_eq!(delivered.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(delivered.into_body(), 65536).await?.as_ref(),
        b"result"
    );
    let response = request(&app, "GET", &content, Some(&tokens[0]), vec![]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(response.into_body(), 32768).await?.as_ref(),
        bytes.as_slice()
    );
    assert_eq!(
        request(&app, "GET", &content, Some(&tokens[1]), vec![])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &app,
            "POST",
            &format!("{path}?logical_path=report.bin"),
            Some(&tokens[0]),
            b"conflict".to_vec()
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    // Same API through a real socket and the shared streaming client, including create_new downloads.
    use sha2::{Digest, Sha256};
    use zen_agent_client::auth::{InMemoryProtectedSecretBackend, ProtectedSecretBackend};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let endpoint = format!("http://{address}");
    let network = zen_agent_service::team_auth::router(
        zen_agent_service::team_auth::TeamIngress::new(auth, &format!("https://{address}"), None)?
            .with_workspace_files(store.clone(), temp.path().join("users"))?
            .with_session_containers(containers.clone())?,
    );
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        axum::serve(listener, network)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
    });
    let backend = InMemoryProtectedSecretBackend::default();
    backend
        .set_secret(
            &format!("team-api:v1:{:x}", Sha256::digest(endpoint.as_bytes())),
            &tokens[0],
        )
        .await?;
    let client = zen_agent_client::workspace::WorkspaceClient::with_backend(endpoint, backend)?;
    let source = temp.path().join("upload.bin");
    std::fs::write(&source, &bytes)?;
    let uploaded = client
        .upload(&workspace_id, &source, "client.bin", None)
        .await?;
    assert!(client.list(&workspace_id).await?.as_array().unwrap().len() >= 2);
    let destination = temp.path().join("download.bin");
    client
        .download_file(
            &workspace_id,
            uploaded["file_id"].as_str().unwrap(),
            1,
            &destination,
        )
        .await?;
    assert_eq!(std::fs::read(&destination)?, bytes);
    assert!(client
        .download_artifact(&artifact.artifact_id, &destination)
        .await
        .is_err());
    assert_eq!(std::fs::read(&destination)?, bytes);
    let artifact_destination = temp.path().join("artifact.bin");
    client
        .download_artifact(&artifact.artifact_id, &artifact_destination)
        .await?;
    assert_eq!(std::fs::read(&artifact_destination)?, b"result");
    let created=client.create_session(&workspace_id,serde_json::json!([{"kind":"artifact","artifact_id":artifact.artifact_id,"target_path":"result.bin"}])).await?;
    let next_sid = zen_agent_domain::SessionId(uuid::Uuid::parse_str(
        created["session_id"].as_str().unwrap(),
    )?);
    let _ = stop.send(());
    server.await??;
    cleanup_live_container(&service, actor_a.as_ref().unwrap(), &sid).await?;
    cleanup_live_container(&service, actor_a.as_ref().unwrap(), &next_sid).await?;
    assert_eq!(
        request(
            &app,
            "DELETE",
            &format!("{path}/{file}"),
            Some(&tokens[0]),
            vec![]
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    Ok(())
}

fn workspace_containers() -> Result<Arc<dyn zen_agent_ports::SessionContainerPort>> {
    #[cfg(target_os = "linux")]
    if let Some(path) = std::env::var_os("ZEN_AGENT_SESSION_DOCKER_PROFILE") {
        let path = std::path::PathBuf::from(path);
        let profile: zen_agent_core::DockerSandboxProfileConfig =
            serde_json::from_slice(&std::fs::read(&path)?)?;
        let policy =
            zen_agent_adapters::inspect_docker_service_root_policy(path.parent().unwrap())?;
        return Ok(Arc::new(zen_agent_adapters::DockerSessionContainers::new(
            profile,
            policy,
            Arc::new(zen_agent_adapters::ProcessDockerCliTransport),
        )?));
    }
    Ok(Arc::new(session_workspace::FakeContainer::default()))
}

async fn cleanup_live_container(
    service: &WorkspaceService,
    actor: &ActorContext,
    session: &zen_agent_domain::SessionId,
) -> Result<()> {
    service.stop_session_container(actor, session).await?;
    #[cfg(target_os = "linux")]
    if let Some(path) = std::env::var_os("ZEN_AGENT_SESSION_DOCKER_PROFILE") {
        use sha2::{Digest, Sha256};
        let path = std::path::PathBuf::from(path);
        let profile: zen_agent_core::DockerSandboxProfileConfig =
            serde_json::from_slice(&std::fs::read(&path)?)?;
        let policy =
            zen_agent_adapters::inspect_docker_service_root_policy(path.parent().unwrap())?;
        let name = format!(
            "zen-session-{}-{}",
            &format!(
                "{:x}",
                Sha256::digest(policy.root.to_string_lossy().as_bytes())
            )[..12],
            session.0.simple()
        );
        let status = tokio::process::Command::new(&profile.control.cli_path)
            .env_clear()
            .args([
                "--host",
                &profile.control.endpoint,
                "--config",
                &policy.root.join("docker-control-config").to_string_lossy(),
                "rm",
                &name,
            ])
            .status()
            .await?;
        anyhow::ensure!(status.success(), "live HTTP container cleanup failed");
    }
    let _ = (service, actor, session);
    Ok(())
}

#[tokio::test]
async fn team_health_keeps_liveness_separate_from_data_readiness() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("state.db").display()).replace('\\', "/");
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let auth = Arc::new(TeamAuthService::new(store.clone(), store, None).await?);
    let app = zen_agent_service::team_auth::router(zen_agent_service::team_auth::TeamIngress::new(
        auth,
        "https://zen.example",
        None,
    )?);
    assert_eq!(
        request(&app, "GET", "/health/live", None, vec![])
            .await
            .status(),
        StatusCode::OK
    );
    let ready = request(&app, "GET", "/health/ready", None, vec![]).await;
    assert_eq!(ready.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = to_bytes(ready.into_body(), 4096).await?;
    let body: serde_json::Value = serde_json::from_slice(&body)?;
    assert_eq!(body["ready"], false);
    assert_eq!(body["data_ready"], false);
    Ok(())
}
