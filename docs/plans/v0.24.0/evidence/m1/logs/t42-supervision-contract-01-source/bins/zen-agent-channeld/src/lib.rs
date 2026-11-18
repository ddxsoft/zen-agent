pub mod client;
pub mod config;
pub mod email_poll;
pub mod feishu_webhook;
pub mod health;
pub mod registry;
mod runtime;
pub mod supervision;

use anyhow::Result;
use config::ChanneldConfig;
use health::ChanneldHealthSnapshot;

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
    runtime::run(config, shutdown).await
}

pub async fn run_channeld_runtime_until_shutdown(
    config: ChanneldConfig,
) -> Result<ChanneldHealthSnapshot> {
    run_channeld_runtime(config, async {
        #[cfg(unix)]
        {
            if let Ok(mut term) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
                return;
            }
        }
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
}
