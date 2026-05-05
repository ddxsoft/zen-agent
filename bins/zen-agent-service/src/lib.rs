pub mod config;
pub mod grpc;

use anyhow::Result;
use std::future::pending;
use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use tokio::net::TcpListener;
use zen_agent_core::initialize_workspace_local_profile;

use crate::config::ResolvedServiceConfig;

pub async fn run(addr: SocketAddr) -> Result<()> {
    run_with_config(ResolvedServiceConfig {
        bind_address: addr,
        database_url: config::default_database_url(),
        profile_dir: config::default_profile_dir(),
    })
    .await
}

pub async fn run_with_config(config: ResolvedServiceConfig) -> Result<()> {
    let listener = TcpListener::bind(config.bind_address).await?;
    let local_addr = listener.local_addr()?;
    tracing::info!(
        %local_addr,
        profile_dir = %config.profile_dir.display(),
        "serving zen-agent control-plane"
    );
    grpc::serve_with_listener_shutdown_and_database_url(listener, config.database_url, pending()).await
}

pub fn initialize_profile(root_dir: Option<&Path>) -> Result<zen_agent_core::LocalProfileLayout> {
    let root = root_dir.unwrap_or_else(|| Path::new("."));
    initialize_workspace_local_profile(root)
}

pub async fn run_with_listener_shutdown<F>(listener: TcpListener, shutdown: F) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    run_with_listener_shutdown_and_database_url(listener, config::default_database_url(), shutdown)
        .await
}

pub async fn run_with_listener_shutdown_and_database_url<F>(
    listener: TcpListener,
    database_url: String,
    shutdown: F,
) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    grpc::serve_with_listener_shutdown_and_database_url(listener, database_url, shutdown).await
}
