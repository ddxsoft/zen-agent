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

pub fn package_name() -> &'static str {
    "zen-agent-channeld"
}

pub fn run_m1_serve_skeleton(config: ChanneldConfig) -> Result<ChanneldHealthSnapshot> {
    config.validate()?;
    if config.feishu_webhook.enabled || config.email_poll.enabled || config.health.enabled {
        return Err(anyhow::anyhow!(
            "channeld runtime loops are not implemented until v0.11.1-M4"
        ));
    }
    Ok(ChanneldHealthSnapshot::from_config(&config))
}
