use anyhow::Result;
use clap::{Parser, Subcommand};
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "zen-team",
    about = "zen-agent Linux small-team server runtime and host administration CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Serve the multi-user team runtime (fail-closed: requires auth.mode = team_enforced).
    Serve {
        #[arg(long)]
        bind_address: Option<SocketAddr>,
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
    },
    /// Host-only team bootstrap: users, projects, members, and pairing codes. Never serves requests.
    TeamAdmin {
        #[arg(long)]
        database_url: String,
        #[command(subcommand)]
        command: zen_agent_service::team_admin::TeamAdminCommand,
    },
    /// Check Linux Team host prerequisites without serving requests.
    CheckTeamDeployment {
        #[arg(long)]
        profile_dir: PathBuf,
    },
    /// Read-only ownership report. Never starts the service or migrates the database.
    CheckTeamOpenGate {
        #[arg(long)]
        database_url: String,
    },
    /// Host-only repository credential registration and revocation.
    RepositoryCredential {
        #[arg(long)]
        database_url: String,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
        #[command(subcommand)]
        command: zen_agent_service::repository::RepositoryCredentialCommand,
    },
    /// Zero-dependency HTTP liveness probe for container HEALTHCHECK.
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
    zen_agent_service::run_on_service_thread("zen-team", service_main)
}

#[tokio::main]
async fn service_main() -> Result<()> {
    zen_agent_service::logging::init_tracing()?;
    match Cli::parse().command {
        Command::Serve {
            bind_address,
            database_url,
            profile_dir,
        } => {
            let config = zen_agent_service::config::resolve_team_service_config(
                bind_address,
                database_url,
                profile_dir,
            )?;
            zen_team::validate_team_serve_config(&config)?;
            Box::pin(zen_agent_service::run_with_config(config)).await
        }
        Command::TeamAdmin {
            database_url,
            command,
        } => zen_agent_service::team_admin::run(&database_url, command).await,
        Command::CheckTeamDeployment { profile_dir } => {
            let report = Box::pin(zen_agent_service::team_deployment::check(profile_dir)).await;
            println!("{}", serde_json::to_string_pretty(&report)?);
            anyhow::ensure!(report.ready(), "Team deployment preflight failed");
            Ok(())
        }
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
        Command::RepositoryCredential {
            database_url,
            profile_dir,
            command,
        } => {
            zen_agent_service::repository::run_credential(
                &database_url,
                profile_dir.as_deref(),
                command,
            )
            .await
        }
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
