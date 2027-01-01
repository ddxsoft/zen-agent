use anyhow::Result;
use clap::{Parser, Subcommand};
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "zen-personal",
    about = "zen-agent single-user local runtime daemon and profile CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Serve the single-user local runtime (fail-closed: requires auth.mode = local_dev_single_user).
    Serve {
        #[arg(long)]
        bind_address: Option<SocketAddr>,
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
    },
    /// Initialize a workspace-local `.zen-agent/` personal profile.
    InitProfile {
        #[arg(long)]
        root_dir: Option<PathBuf>,
    },
    /// Approve a read-only HTTP MCP server for personal mobile access.
    ApproveReadonlyHttpMcp {
        #[arg(long)]
        profile_dir: PathBuf,
        #[arg(long)]
        server_id: String,
    },
    /// Confirm a remote stop action from personal mobile access.
    ConfirmRemoteStop {
        #[arg(long)]
        profile_dir: PathBuf,
        #[arg(long)]
        turn_id: String,
        #[arg(long)]
        reason: String,
    },
    /// Zero-dependency HTTP liveness probe.
    Healthcheck {
        #[arg(long)]
        address: Option<String>,
        #[arg(long, default_value = "/health/live")]
        path: String,
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    zen_agent_service::run_on_service_thread("zen-personal", service_main)
}

fn service_main() -> Result<()> {
    zen_agent_service::workbench_runtime()?.block_on(run_service_command())
}

async fn run_service_command() -> Result<()> {
    zen_agent_service::logging::init_tracing()?;
    match Cli::parse().command {
        Command::Serve {
            bind_address,
            database_url,
            profile_dir,
        } => {
            let config = zen_agent_service::config::resolve_personal_service_config(
                bind_address,
                database_url,
                profile_dir,
            )?;
            zen_personal::validate_personal_serve_config(&config)?;
            Box::pin(zen_agent_service::run_with_config(config)).await
        }
        Command::InitProfile { root_dir } => {
            let layout = zen_agent_service::initialize_personal_profile(root_dir.as_deref())?;
            println!("profile_dir: {}", layout.profile_dir.display());
            println!(
                "service_config_path: {}",
                layout.service_config_path.display()
            );
            println!(
                "client_config_path: {}",
                layout.client_config_path.display()
            );
            println!("state_db_path: {}", layout.state_db_path.display());
            Ok(())
        }
        Command::ApproveReadonlyHttpMcp {
            profile_dir,
            server_id,
        } => zen_agent_service::mobile::approve_readonly_http_mcp(profile_dir, &server_id).await,
        Command::ConfirmRemoteStop {
            profile_dir,
            turn_id,
            reason,
        } => zen_agent_service::mobile::confirm_remote_stop(profile_dir, &turn_id, &reason).await,
        Command::Healthcheck {
            address,
            path,
            host,
            profile_dir,
        } => {
            zen_agent_service::run_healthcheck_with_profile(
                address.as_deref(),
                &path,
                host.as_deref(),
                profile_dir.as_deref(),
            )
            .await
        }
    }
}
