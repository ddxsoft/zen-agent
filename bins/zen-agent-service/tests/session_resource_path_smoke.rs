use anyhow::Result;
use tokio::{net::TcpListener, sync::oneshot, time::Duration};
use uuid::Uuid;
use zen_agent_proto::control::{
    health_control_client::HealthControlClient, session_control_client::SessionControlClient,
    GetSessionShellRequest, HealthCheckRequest, StartSessionRequest,
    ValidateSessionResourcePathRequest,
};

#[tokio::test]
async fn session_resource_path_validation_is_canonical_and_session_scoped() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("workspace");
    let project = workspace.join("project");
    let source = project.join("src").join("lib.rs");
    let outside = temp.path().join("workspace-other");
    std::fs::create_dir_all(source.parent().expect("source parent"))?;
    std::fs::create_dir_all(&outside)?;
    std::fs::write(&source, "TOP_SECRET_RESOURCE_CONTENT")?;
    let outside_file = outside.join("outside.rs");
    std::fs::write(&outside_file, "outside")?;

    let layout = zen_agent_core::initialize_workspace_local_profile(&workspace)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.workspace_root = std::fs::canonicalize(&workspace)?;
    config.scheduler.enabled = false;

    let (endpoint, shutdown, server) = spawn_service(config).await?;
    let mut client = SessionControlClient::connect(endpoint).await?;
    let shell = client
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();
    assert!(shell
        .supported_rpcs
        .iter()
        .any(|rpc| rpc == "ValidateSessionResourcePath"));
    let started = client
        .start_session(StartSessionRequest {
            working_directory: project.to_string_lossy().to_string(),
        })
        .await?
        .into_inner();

    let validated = client
        .validate_session_resource_path(ValidateSessionResourcePathRequest {
            session_id: started.session_id.clone(),
            candidate_path: source.to_string_lossy().to_string(),
        })
        .await?
        .into_inner();
    assert_eq!(
        std::path::PathBuf::from(&validated.canonical_path),
        std::fs::canonicalize(&source)?
    );
    assert!(!validated
        .canonical_path
        .contains("TOP_SECRET_RESOURCE_CONTENT"));

    let missing_session = client
        .validate_session_resource_path(ValidateSessionResourcePathRequest {
            session_id: Uuid::new_v4().to_string(),
            candidate_path: source.to_string_lossy().to_string(),
        })
        .await
        .expect_err("unknown session");
    assert_eq!(missing_session.code(), tonic::Code::NotFound);

    for candidate in [
        "relative/src/lib.rs".to_owned(),
        project.join("missing.rs").to_string_lossy().to_string(),
        outside_file.to_string_lossy().to_string(),
    ] {
        let error = client
            .validate_session_resource_path(ValidateSessionResourcePathRequest {
                session_id: started.session_id.clone(),
                candidate_path: candidate,
            })
            .await
            .expect_err("invalid resource path");
        assert_eq!(error.code(), tonic::Code::InvalidArgument);
    }

    #[cfg(windows)]
    {
        let link = project.join("outside-link.rs");
        if std::os::windows::fs::symlink_file(&outside_file, &link).is_ok() {
            let error = client
                .validate_session_resource_path(ValidateSessionResourcePathRequest {
                    session_id: started.session_id,
                    candidate_path: link.to_string_lossy().to_string(),
                })
                .await
                .expect_err("reparse target outside root");
            assert_eq!(error.code(), tonic::Code::InvalidArgument);
        }
    }

    let _ = shutdown.send(());
    server.await??;
    Ok(())
}

async fn spawn_service(
    config: zen_agent_service::config::ResolvedServiceConfig,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    for _ in 0..40 {
        if let Ok(mut health) = HealthControlClient::connect(endpoint.clone()).await {
            if health.check(HealthCheckRequest {}).await.is_ok() {
                return Ok((endpoint, shutdown_tx, server));
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(anyhow::anyhow!("service did not become healthy"))
}

fn seed_default_skill_descriptors(layout: &zen_agent_core::LocalProfileLayout) -> Result<()> {
    for (file, name) in [
        ("safe-execution.json", "skill.safe-execution"),
        ("workspace-research.json", "skill.workspace-research"),
    ] {
        std::fs::write(
            layout.profile_dir.join("skills").join(file),
            format!(
                r#"{{"name":"{name}","description":"test","access_mode":"PromptContext","context_blocks":[],"may_be_runtime_owner":false}}"#
            ),
        )?;
    }
    Ok(())
}
