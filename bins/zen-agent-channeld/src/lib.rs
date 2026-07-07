pub mod client;
pub mod config;
pub mod email_poll;
pub mod feishu_webhook;
pub mod health;
pub mod registry;
pub mod supervision;

use anyhow::Result;
use config::ChanneldConfig;
use health::ChanneldHealthSnapshot;
use supervision::{snapshot_from_runtime, ChanneldRuntimeState};

pub fn package_name() -> &'static str {
    "zen-agent-channeld"
}

pub fn run_m1_serve_skeleton(config: ChanneldConfig) -> Result<ChanneldHealthSnapshot> {
    config.validate()?;
    Ok(ChanneldHealthSnapshot::from_config(&config))
}

pub async fn run_channeld_runtime<S>(
    config: ChanneldConfig,
    shutdown: S,
) -> Result<ChanneldHealthSnapshot>
where
    S: std::future::Future<Output = ()> + Send + 'static,
{
    config.validate()?;
    let mut state = ChanneldRuntimeState {
        service_connection_state: "configured".to_owned(),
        listener_state: if config.feishu_webhook.enabled {
            "configured".to_owned()
        } else {
            "disabled".to_owned()
        },
        poll_state: if config.email_poll.enabled {
            "configured".to_owned()
        } else {
            "disabled".to_owned()
        },
        ..ChanneldRuntimeState::default()
    };

    shutdown.await;
    state.shutdown_requested = true;
    state.listener_state = if config.feishu_webhook.enabled {
        "stopped".to_owned()
    } else {
        "disabled".to_owned()
    };
    state.poll_state = if config.email_poll.enabled {
        "stopped".to_owned()
    } else {
        "disabled".to_owned()
    };
    Ok(snapshot_from_runtime(&config, &state))
}

pub async fn run_channeld_runtime_until_shutdown(
    config: ChanneldConfig,
) -> Result<ChanneldHealthSnapshot> {
    run_channeld_runtime(config, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
}
