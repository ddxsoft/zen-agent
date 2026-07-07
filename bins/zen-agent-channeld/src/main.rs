use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use zen_agent_channeld::config::load_channeld_config;

#[derive(Debug, Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    CheckConfig {
        #[arg(long)]
        config: Option<PathBuf>,
    },
    HealthSnapshot {
        #[arg(long)]
        config: Option<PathBuf>,
    },
    Serve {
        #[arg(long)]
        config: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    match Cli::parse().command {
        Command::CheckConfig { config } => {
            let config = load_channeld_config(config.as_deref())?;
            println!("{}", serde_json::to_string_pretty(&config.redacted_summary())?);
            Ok(())
        }
        Command::HealthSnapshot { config } => {
            let config = load_channeld_config(config.as_deref())?;
            let snapshot = zen_agent_channeld::health::ChanneldHealthSnapshot::from_config(&config);
            println!("{}", snapshot.redacted_json()?);
            Ok(())
        }
        Command::Serve { config } => {
            let config = load_channeld_config(config.as_deref())?;
            tracing::info!(
                feishu_webhook_enabled = config.feishu_webhook.enabled,
                email_poll_enabled = config.email_poll.enabled,
                health_enabled = config.health.enabled,
                "channeld M1 command loaded config without starting runtime loops"
            );
            Ok(())
        }
    }
}
