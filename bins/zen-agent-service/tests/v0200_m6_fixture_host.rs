use anyhow::Result;
use sha2::{Digest, Sha256};
use zen_agent_app::ConstrainedProcessDescriptorRegistrationForTest;
use zen_agent_domain::SecurityDigest;
use zen_agent_proto::control::{health_control_client::HealthControlClient, HealthCheckRequest};

#[tokio::test]
async fn grpc_fixture_host_rejects_unvalidated_descriptor_before_serving() -> Result<()> {
    let root = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(root.path())?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let registration = ConstrainedProcessDescriptorRegistrationForTest {
        descriptor_file: root.path().join("missing-m6-descriptor.json"),
        authorization_root: root.path().to_path_buf(),
        source_root: root.path().to_path_buf(),
        bundle_root: root.path().to_path_buf(),
        expected_executable_sha256: SecurityDigest::parse(format!("sha256:{}", "a".repeat(64)))?,
        image_platform: "linux/amd64".to_owned(),
    };
    assert!(zen_agent_service::grpc::serve_with_listener_shutdown_config_and_constrained_descriptor_for_test(
        listener,
        config,
        registration,
        async {},
    )
    .await
    .is_err());
    Ok(())
}

#[tokio::test]
async fn grpc_fixture_host_opens_with_closed_descriptor_and_no_docker() -> Result<()> {
    let root = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(root.path())?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    let registration = valid_registration(root.path())?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let service = tokio::spawn(async move {
        zen_agent_service::grpc::serve_with_listener_shutdown_config_and_constrained_descriptor_for_test(
            listener,
            config,
            registration,
            async move { let _ = stop_rx.await; },
        )
        .await
    });
    let mut observed = false;
    for _ in 0..40 {
        if let Ok(mut client) = HealthControlClient::connect(endpoint.clone()).await {
            if let Ok(response) = client.check(HealthCheckRequest {}).await {
                observed = response.into_inner().status == "SERVING";
                if observed {
                    break;
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let _ = stop_tx.send(());
    service.await??;
    assert!(observed, "fixture host never served health");
    Ok(())
}

fn valid_registration(
    root: &std::path::Path,
) -> Result<ConstrainedProcessDescriptorRegistrationForTest> {
    let auth = root.join("snapshot");
    let source = auth.join("source");
    let bundle = auth.join("bundle");
    for directory in [
        &source,
        &bundle,
        &auth.join("scratch"),
        &auth.join("output"),
    ] {
        std::fs::create_dir_all(directory)?;
    }
    let mut executable = vec![0_u8; 120];
    let size = executable.len() as u64;
    executable[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    executable[16..18].copy_from_slice(&2_u16.to_le_bytes());
    executable[18..20].copy_from_slice(&62_u16.to_le_bytes());
    executable[20..24].copy_from_slice(&1_u32.to_le_bytes());
    executable[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    executable[32..40].copy_from_slice(&64_u64.to_le_bytes());
    executable[52..54].copy_from_slice(&64_u16.to_le_bytes());
    executable[54..56].copy_from_slice(&56_u16.to_le_bytes());
    executable[56..58].copy_from_slice(&1_u16.to_le_bytes());
    executable[64..68].copy_from_slice(&1_u32.to_le_bytes());
    executable[68..72].copy_from_slice(&5_u32.to_le_bytes());
    executable[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    executable[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    executable[96..104].copy_from_slice(&size.to_le_bytes());
    executable[104..112].copy_from_slice(&size.to_le_bytes());
    executable[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
    let digest = format!("sha256:{:x}", Sha256::digest(&executable));
    std::fs::write(bundle.join("tool"), executable)?;
    std::fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision": "v0.20.0-workload-bundle-v1",
            "platform": "linux",
            "entry": "tool",
            "entry_sha256": digest,
            "interpreter": null,
            "dependencies": []
        }))?,
    )?;
    Ok(ConstrainedProcessDescriptorRegistrationForTest {
        descriptor_file: std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/fixtures/v0200-m6-constrained-test/descriptor.json"),
        authorization_root: auth,
        source_root: source,
        bundle_root: bundle,
        expected_executable_sha256: SecurityDigest::parse(digest)?,
        image_platform: "linux/amd64".to_owned(),
    })
}
