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
    /// Host-only repository credential registration and revocation.
    RepositoryCredential {
        #[arg(long)]
        database_url: String,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
        #[command(subcommand)]
        command: zen_agent_service::repository::RepositoryCredentialCommand,
    },
    /// Read-only ownership report. Never starts the service or migrates the database.
    CheckTeamOpenGate {
        #[arg(long)]
        database_url: String,
    },
    /// Check Linux Team host prerequisites without serving requests.
    CheckTeamDeployment {
        #[arg(long)]
        profile_dir: PathBuf,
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
    /// Zero-dependency HTTP liveness probe for container HEALTHCHECK.
    Healthcheck {
        #[arg(long, default_value = "127.0.0.1:8089")]
        address: String,
        #[arg(long, default_value = "/health/live")]
        path: String,
        #[arg(long)]
        host: Option<String>,
    },
}

const DEFAULT_EXPLICIT_STACK_BYTES: usize = 16 * 1024 * 1024;

#[cfg(feature = "stack-probe")]
mod stack_probe {
    use super::DEFAULT_EXPLICIT_STACK_BYTES;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum StackSizeChoice {
        Default,
        Bytes(usize),
    }

    impl StackSizeChoice {
        fn label(self) -> String {
            match self {
                Self::Default => "default".to_owned(),
                Self::Bytes(n) => n.to_string(),
            }
        }
    }

    #[derive(Debug, Clone)]
    pub(super) struct ProbeConfig {
        pub(super) path: String,
        pub(super) size: StackSizeChoice,
    }

    pub(super) fn load() -> anyhow::Result<Option<ProbeConfig>> {
        let path = std::env::var("ZEN_STACK_PROBE_PATH").ok();
        let bytes = std::env::var("ZEN_STACK_PROBE_BYTES").ok();
        match (path, bytes) {
            (None, None) => Ok(None),
            (Some(_), None) | (None, Some(_)) => {
                anyhow::bail!("ZEN_STACK_PROBE_PATH and ZEN_STACK_PROBE_BYTES must be set together")
            }
            (Some(path), Some(bytes)) => {
                anyhow::ensure!(
                    path == "service",
                    "unsupported ZEN_STACK_PROBE_PATH for zen-agent-service: {path}"
                );
                let size = if bytes == "default" {
                    StackSizeChoice::Default
                } else {
                    let parsed = bytes.parse::<usize>().map_err(|_| {
                        anyhow::anyhow!("invalid ZEN_STACK_PROBE_BYTES value: {bytes}")
                    })?;
                    anyhow::ensure!(parsed > 0, "ZEN_STACK_PROBE_BYTES must be positive");
                    StackSizeChoice::Bytes(parsed)
                };
                Ok(Some(ProbeConfig { path, size }))
            }
        }
    }

    pub(super) fn apply_thread_stack(
        builder: std::thread::Builder,
        probe: Option<&ProbeConfig>,
    ) -> std::thread::Builder {
        match probe {
            Some(cfg) if cfg.path == "service" => match cfg.size {
                StackSizeChoice::Default => builder,
                StackSizeChoice::Bytes(n) => builder.stack_size(n),
            },
            _ => builder.stack_size(DEFAULT_EXPLICIT_STACK_BYTES),
        }
    }

    #[cfg(windows)]
    fn current_native_stack_bytes() -> Option<usize> {
        extern "system" {
            fn GetCurrentThreadStackLimits(low_limit: *mut usize, high_limit: *mut usize);
        }
        let mut low = 0usize;
        let mut high = 0usize;
        unsafe {
            GetCurrentThreadStackLimits(&mut low, &mut high);
        }
        Some(high.saturating_sub(low))
    }

    #[cfg(not(windows))]
    fn current_native_stack_bytes() -> Option<usize> {
        None
    }

    pub(super) fn emit_handshake(probe: Option<&ProbeConfig>, status: &str) {
        let Some(cfg) = probe.filter(|c| c.path == "service") else {
            return;
        };
        let current = std::thread::current();
        let tid = format!("{:?}", current.id()).replace(' ', "");
        let tname = current.name().unwrap_or("unnamed").replace(' ', "_");
        let native = current_native_stack_bytes()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "unavailable".to_owned());
        eprintln!(
            "ZEN_STACK_PROBE path=service requested={} thread_id={} thread_name={} native_stack_bytes={} status={}",
            cfg.size.label(),
            tid,
            tname,
            native,
            status
        );
    }
}

fn main() -> Result<()> {
    #[cfg(feature = "stack-probe")]
    let probe = stack_probe::load()?;
    // Debug builds of the serve future exceed the 1 MiB Windows main stack.
    let builder = std::thread::Builder::new().name("zen-agent-service".to_owned());
    #[cfg(feature = "stack-probe")]
    let builder = stack_probe::apply_thread_stack(builder, probe.as_ref());
    #[cfg(not(feature = "stack-probe"))]
    let builder = builder.stack_size(DEFAULT_EXPLICIT_STACK_BYTES);
    builder
        .spawn(move || {
            #[cfg(feature = "stack-probe")]
            stack_probe::emit_handshake(probe.as_ref(), "entered");
            service_main()
        })
        .expect("service thread")
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

#[tokio::main]
async fn service_main() -> Result<()> {
    zen_agent_service::logging::init_tracing()?;
    match Cli::parse().command {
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
        Command::CheckTeamDeployment { profile_dir } => {
            let report = Box::pin(zen_agent_service::team_deployment::check(profile_dir)).await;
            println!("{}", serde_json::to_string_pretty(&report)?);
            anyhow::ensure!(report.ready(), "Team deployment preflight failed");
            Ok(())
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
            Box::pin(zen_agent_service::run_with_config(config)).await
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
        Command::Healthcheck {
            address,
            path,
            host,
        } => run_healthcheck(&address, &path, host.as_deref()).await,
    }
}

async fn run_healthcheck(address: &str, path: &str, host: Option<&str>) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let address = std::env::var("ZEN_AGENT_HEALTHCHECK_ADDRESS")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| address.to_owned());
    let host_header = host
        .map(str::to_owned)
        .or_else(|| {
            std::env::var("ZEN_AGENT_HEALTHCHECK_HOST")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .unwrap_or_else(|| address.clone());
    let mut stream = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::net::TcpStream::connect(&address),
    )
    .await??;
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut buf = [0u8; 256];
    let n =
        tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut buf)).await??;
    let head = std::str::from_utf8(&buf[..n]).unwrap_or("");
    let status_line = head.lines().next().unwrap_or("");
    anyhow::ensure!(
        status_line.starts_with("HTTP/1.1 200") || status_line.starts_with("HTTP/1.0 200"),
        "healthcheck failed: `{status_line}`"
    );
    Ok(())
}
