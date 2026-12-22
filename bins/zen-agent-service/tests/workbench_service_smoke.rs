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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workbench_provider_switch_stays_consistent_with_grpc() -> Result<()> {
    use zen_agent_proto::control::{
        provider_control_client::ProviderControlClient, CreateProviderProfileRequest,
        GetProviderStatusRequest, ListProviderProfilesRequest,
    };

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
    profile["chat_model"] = json!({
        "provider": "stub",
        "base_url": null,
        "model": "stub",
        "api_key_env": "OPENAI_API_KEY",
        "timeout_secs": 30,
        "capabilities": {
            "streaming": true,
            "tool_calls": true,
            "max_context_units": 8000,
            "unsupported_feature_reason": null
        },
        "models": [
            {
                "model": "stub",
                "display_name": "Stub",
                "max_context_units": 8000,
                "supports_tools": true,
                "supports_streaming": true
            },
            {
                "model": "stub-alt",
                "display_name": "Stub Alt",
                "max_context_units": 4000,
                "supports_tools": true,
                "supports_streaming": true
            }
        ]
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
    let grpc_endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::task::spawn_blocking(move || {
        zen_agent_service::run_on_service_thread("zen-workbench-provider-smoke", move || {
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
    let token = document["bootstrap_token"]
        .as_str()
        .ok_or_else(|| anyhow!("bootstrap_token missing"))?
        .to_owned();
    let listen_address = document["listen_address"]
        .as_str()
        .ok_or_else(|| anyhow!("listen_address missing"))?
        .to_owned();
    let client = reqwest::Client::builder().no_proxy().build()?;
    let base = format!("http://{listen_address}/api/workbench/v1");

    let capabilities = loop {
        match client
            .get(format!("{base}/capabilities"))
            .bearer_auth(&token)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                break response.json::<Value>().await?;
            }
            Ok(_) | Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Ok(response) => return Err(anyhow!("capabilities returned {}", response.status())),
            Err(error) => return Err(anyhow!("workbench unreachable: {error}")),
        }
    };
    assert_eq!(capabilities["features"]["provider_control"], true);

    let models: Value = client
        .get(format!("{base}/provider/models"))
        .bearer_auth(&token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(models["active_model"], "stub");
    let model_names = models["models"]
        .as_array()
        .expect("models")
        .iter()
        .filter_map(|model| model["model"].as_str())
        .collect::<Vec<_>>();
    assert!(model_names.contains(&"stub"));
    assert!(model_names.contains(&"stub-alt"));

    let mut grpc = ProviderControlClient::connect(grpc_endpoint).await?;
    grpc.create_provider_profile(CreateProviderProfileRequest {
        profile_json: json!({
            "profile_name": "backup",
            "provider": "stub",
            "api_format": "stub",
            "auth_source": "none",
            "default_model": "backup-model",
            "active_model": "backup-model",
            "allowed_models": [{
                "model": "backup-model",
                "display_name": "Backup",
                "max_context_units": 4000,
                "supports_tools": true,
                "supports_streaming": true
            }],
            "max_context_units": 4000,
            "auto_compact_threshold": 3000
        })
        .to_string(),
    })
    .await?;

    let profiles: Value = client
        .get(format!("{base}/provider/profiles"))
        .bearer_auth(&token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(profiles["schema_version"], "zen.workbench/v1");
    assert_eq!(profiles["active_profile_name"], "default");
    let profile_names = profiles["profiles"]
        .as_array()
        .expect("profiles")
        .iter()
        .filter_map(|profile| profile["profile_name"].as_str())
        .collect::<Vec<_>>();
    assert!(profile_names.contains(&"default"));
    assert!(profile_names.contains(&"backup"));

    let switched_model = client
        .put(format!("{base}/provider/model"))
        .bearer_auth(&token)
        .json(&json!({"model": "stub-alt"}))
        .send()
        .await?;
    assert_eq!(switched_model.status(), 200);
    let switched_model: Value = switched_model.json().await?;
    assert_eq!(switched_model["previous_model"], "stub");
    assert_eq!(switched_model["status"]["active_model"], "stub-alt");
    assert_eq!(switched_model["status"]["active_profile_name"], "default");
    for forbidden in ["api_key", "secret_ref", "bootstrap_token"] {
        assert!(
            !switched_model.to_string().contains(forbidden),
            "{forbidden}: {switched_model}"
        );
    }
    let grpc_status = grpc
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("status");
    assert_eq!(grpc_status.active_model, "stub-alt");

    let invalid_switch = client
        .put(format!("{base}/provider/model"))
        .bearer_auth(&token)
        .json(&json!({"model": "does-not-exist"}))
        .send()
        .await?;
    assert_eq!(invalid_switch.status(), 400);
    let invalid_switch: Value = invalid_switch.json().await?;
    assert_eq!(invalid_switch["schema_version"], "zen.workbench.error/v1");
    assert_eq!(invalid_switch["error"], "workbench.invalid_input");

    let switched_profile = client
        .put(format!("{base}/provider/profile"))
        .bearer_auth(&token)
        .json(&json!({"profile_name": "backup"}))
        .send()
        .await?;
    assert_eq!(switched_profile.status(), 200);
    let switched_profile: Value = switched_profile.json().await?;
    assert_eq!(switched_profile["previous_profile_name"], "default");
    assert_eq!(switched_profile["status"]["active_profile_name"], "backup");
    assert_eq!(switched_profile["status"]["active_model"], "backup-model");
    let grpc_status = grpc
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("status");
    assert_eq!(grpc_status.active_model, "backup-model");
    let grpc_profiles = grpc
        .list_provider_profiles(ListProviderProfilesRequest {})
        .await?
        .into_inner();
    assert_eq!(grpc_profiles.active_profile_name, "backup");

    let missing_profile = client
        .put(format!("{base}/provider/profile"))
        .bearer_auth(&token)
        .json(&json!({"profile_name": "missing"}))
        .send()
        .await?;
    assert_eq!(missing_profile.status(), 404);
    let missing_profile: Value = missing_profile.json().await?;
    assert_eq!(missing_profile["error"], "workbench.not_found");

    let _ = shutdown_tx.send(());
    let joined = tokio::time::timeout(Duration::from_secs(15), server_task)
        .await
        .map_err(|_| anyhow!("service shutdown timed out"))?;
    joined??;
    assert!(!runtime_path.exists());
    Ok(())
}
