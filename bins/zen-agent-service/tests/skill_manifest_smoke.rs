use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use tokio::{net::TcpListener, sync::oneshot, time::Duration};
use zen_agent_proto::control::{
    skill_control_client::SkillControlClient, ListSkillPackagesRequest,
};

#[test]
fn grpc_skill_summary_carries_the_served_package_manifest() -> Result<()> {
    // Windows debug builds of the full service need more than the test
    // runner's default stack during startup.
    std::thread::Builder::new()
        .name("skill-manifest-smoke".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(Box::pin(check_served_skill_manifest()))
        })?
        .join()
        .map_err(|_| anyhow::anyhow!("skill package service test panicked"))?
}

async fn check_served_skill_manifest() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let package = layout.profile_dir.join("skills").join("manifest-demo");
    std::fs::create_dir_all(&package)?;
    let main =
        b"---\nname: manifest-demo\ndescription: Demo\nversion: 1.0.0\ncategory: test\n---\nBody\n";
    std::fs::write(package.join("SKILL.md"), main)?;
    let manifest = format!("{:x}  SKILL.md\n", Sha256::digest(main));
    let expected = format!("sha256:{:x}", Sha256::digest(manifest.as_bytes()));

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let server = zen_agent_service::run_with_listener_config_shutdown(listener, config, async {
        let _ = shutdown_rx.await;
    });
    let request = async move {
        // Dropping the sender stops the server even if the client setup fails.
        let _shutdown = shutdown_tx;
        let mut client = SkillControlClient::connect(endpoint).await?;
        Ok::<_, anyhow::Error>(
            client
                .list_skill_packages(ListSkillPackagesRequest::default())
                .await?
                .into_inner(),
        )
    };
    let (server_result, reply) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(server, request)
    })
    .await
    .context("skill package service timed out")?;
    server_result?;
    let served = reply?
        .packages
        .into_iter()
        .find(|pkg| pkg.name == "manifest-demo")
        .context("expected the registered skill package")?;
    assert_eq!(served.manifest_sha256.as_deref(), Some(expected.as_str()));
    Ok(())
}
