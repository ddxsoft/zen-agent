use anyhow::Result;
use clap::Parser;
use zen_agent_acp::{config::CliArgs, run_stdio};

#[tokio::main]
async fn main() -> Result<()> {
    let config = CliArgs::parse().try_into()?;
    tracing_subscriber::fmt()
        .with_env_filter("info")
        .with_writer(std::io::stderr)
        .init();
    run_stdio(config).await
}
