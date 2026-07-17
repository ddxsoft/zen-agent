use crate::config::AcpBridgeConfig;
use agent_client_protocol::{Agent, Stdio};
use anyhow::{Context, Result};

pub async fn run_stdio(_config: AcpBridgeConfig) -> Result<()> {
    Agent
        .builder()
        .name("zen-agent-acp")
        .connect_to(Stdio::new())
        .await
        .context("ACP stdio connection failed")
}
