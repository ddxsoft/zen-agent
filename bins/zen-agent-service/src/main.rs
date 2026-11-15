use anyhow::Result;
use clap::{Parser, Subcommand};
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Offline team data inventory and controlled maintenance.
    TeamData {
        #[command(subcommand)]
        command: zen_agent_service::team_data_migration::TeamDataCommand,
    },
    /// Host-only repository credential registration and revocation.
    RepositoryCredential {
        #[arg(long)]
        database_url: String,
        #[command(subcommand)]
        command: zen_agent_service::repository::RepositoryCredentialCommand,
    },
    /// Read-only ownership report. Never starts the service or migrates the database.
    CheckTeamOpenGate {
        #[arg(long)]
        database_url: String,
    },
    Serve {
        #[arg(long)]
        bind_address: Option<SocketAddr>,
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
    },
    ApproveReadonlyHttpMcp {
        #[arg(long)]
        profile_dir: PathBuf,
        #[arg(long)]
        server_id: String,
    },
    ConfirmRemoteStop {
        #[arg(long)]
        profile_dir: PathBuf,
        #[arg(long)]
        turn_id: String,
        #[arg(long)]
        reason: String,
    },
    InitProfile {
        #[arg(long)]
        root_dir: Option<PathBuf>,
    },
    /// Host-only team bootstrap: users, projects and members. Never serves requests.
    TeamAdmin {
        #[arg(long)]
        database_url: String,
        #[command(subcommand)]
        command: zen_agent_service::team_admin::TeamAdminCommand,
    },
}

fn main() -> Result<()> {
    // Debug builds of the serve future exceed the 1 MiB Windows main stack.
    std::thread::Builder::new()
        .name("zen-agent-service".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(service_main)
        .expect("service thread")
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

#[tokio::main]
async fn service_main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    match Cli::parse().command {
        Command::TeamData {command} => zen_agent_service::team_data_migration::run(command).await,
        Command::RepositoryCredential {
            database_url,
            command,
        } => zen_agent_service::repository::run_credential(&database_url, command).await,
        Command::CheckTeamOpenGate { database_url } => {
            let report = zen_agent_service::inspect_team_open_gate(&database_url).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "data_ready": report.data_ready(), "report": &report
                }))?
            );
            report.require_ready()
        }
        Command::Serve {
            bind_address,
            database_url,
            profile_dir,
        } => {
            let config = zen_agent_service::config::resolve_service_config(
                bind_address,
                database_url,
                profile_dir,
            )?;
            zen_agent_service::run_with_config(config).await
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
        Command::InitProfile { root_dir } => {
            let layout = zen_agent_service::initialize_profile(root_dir.as_deref())?;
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
        Command::TeamAdmin {
            database_url,
            command,
        } => zen_agent_service::team_admin::run(&database_url, command).await,
    }
}
