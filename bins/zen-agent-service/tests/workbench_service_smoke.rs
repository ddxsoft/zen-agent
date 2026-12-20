#![cfg(feature = "edition-personal")]

use std::time::Duration;

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn service_local_workbench_writes_discovery_serves_bearer_and_cleans_up() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let mut profile: Value =
        serde_json::from_slice(&std::fs::read(&layout.service_config_path)?)?;
    profile["bind_address"] = json!("127.0.0.1:0");
    profile["workspace_root"] = json!(temp.path());
    profile["local_workbench"] = json!({
        "enabled": true,
        "listen_address": "127.0.0.1:0",
        "allowed_origins": ["http://127.0.0.1:5173"],
        "max_sse_connections": 4
    });
    std::fs::write(&layout.service_config_path, serde_json::to_vec(&profile)?)?;

    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    config.background_scheduler_enabled = false;
    config.channel_delivery_ticker_enabled = false;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::task::spawn_blocking(move || {
        zen_agent_service::run_on_service_thread("zen-workbench-service-smoke", move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(zen_agent_service::run_with_listener_config_shutdown(
                    listener,
                    config,
                    async move {
                        let _ = shutdown_rx.await;
                    },
                ))
        })
    });

    let runtime_path = layout.profile_dir.join("runtime").join("workbench.json");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let document = loop {
        if let Ok(bytes) = std::fs::read(&runtime_path) {
            break serde_json::from_slice::<Value>(&bytes)?;
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow!(
                "service did not write {}",
                runtime_path.display()
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(document["schema_version"], "zen.workbench.runtime/v1");
    assert_eq!(document["pid"], std::process::id());
    assert_eq!(
        document["allowed_origins"],
        json!(["http://127.0.0.1:5173"])
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&runtime_path)?.permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(runtime_path.parent().expect("runtime dir"))?
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    let token = document["bootstrap_token"]
        .as_str()
        .ok_or_else(|| anyhow!("bootstrap_token missing"))?
        .to_owned();
    let listen_address = document["listen_address"]
        .as_str()
        .ok_or_else(|| anyhow!("listen_address missing"))?
        .to_owned();
    let client = reqwest::Client::builder().no_proxy().build()?;
    let capabilities_url = format!("http://{listen_address}/api/workbench/v1/capabilities");
    let response = loop {
        match client
            .get(&capabilities_url)
            .bearer_auth(&token)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => break response,
            Ok(_) | Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Ok(response) => {
                return Err(anyhow!(
                    "workbench listener returned {}",
                    response.status()
                ))
            }
            Err(error) => return Err(anyhow!("workbench listener unreachable: {error}")),
        }
    };
    let body: Value = response.json().await?;
    assert_eq!(body["schema_version"], "zen.workbench/v1");
    assert_eq!(body["edition"], "personal");
    assert_eq!(body["features"]["sse_events"], true);
    assert!(!body.to_string().contains(&token));

    let _ = shutdown_tx.send(());
    let joined = tokio::time::timeout(Duration::from_secs(15), server_task)
        .await
        .map_err(|_| anyhow!("service shutdown timed out"))?;
    joined??;
    assert!(
        !runtime_path.exists(),
        "graceful service shutdown must remove runtime/workbench.json"
    );
    Ok(())
}
