use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use zen_agent_channeld::config::load_channeld_config_inputs;

#[derive(Debug, Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    CheckConfig {
        #[arg(long, conflicts_with = "profile_dir")]
        config: Option<PathBuf>,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
    },
    HealthSnapshot {
        #[arg(long, conflicts_with = "profile_dir")]
        config: Option<PathBuf>,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
    },
    Serve {
        #[arg(long, conflicts_with = "profile_dir")]
        config: Option<PathBuf>,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    match Cli::parse().command {
        Command::CheckConfig {
            config,
            profile_dir,
        } => {
            let config = load_channeld_config_inputs(config.as_deref(), profile_dir.as_deref())?;
            println!(
                "{}",
                serde_json::to_string_pretty(&config.redacted_summary())?
            );
            Ok(())
        }
        Command::HealthSnapshot {
            config,
            profile_dir,
        } => {
            let config = load_channeld_config_inputs(config.as_deref(), profile_dir.as_deref())?;
            let snapshot = zen_agent_channeld::health::ChanneldHealthSnapshot::from_config(&config);
            println!("{}", snapshot.redacted_json()?);
            Ok(())
        }
        Command::Serve {
            config,
            profile_dir,
        } => {
            let config = load_channeld_config_inputs(config.as_deref(), profile_dir.as_deref())?;
            let snapshot = zen_agent_channeld::run_channeld_runtime_until_shutdown(config).await?;
            tracing::info!(
                feishu_webhook_enabled = snapshot.feishu_webhook_enabled,
                email_poll_enabled = snapshot.email_poll_enabled,
                health_enabled = snapshot.health_enabled,
                listener_state = snapshot.listener_state,
                poll_state = snapshot.poll_state,
                shutdown_requested = snapshot.shutdown_requested,
                "channeld runtime stopped"
            );
            Ok(())
        }
    }
}
