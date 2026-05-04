pub mod config;
pub mod grpc;

use anyhow::Result;
use std::future::pending;
use std::future::Future;
use std::net::SocketAddr;
use tokio::net::TcpListener;

pub async fn run(addr: SocketAddr) -> Result<()> {
    let listener = TcpListener::bind(addr).await?;
    let local_addr = listener.local_addr()?;
    tracing::info!(%local_addr, "serving zen-agent control-plane");
    grpc::serve_with_listener_shutdown(listener, pending()).await
}

pub async fn run_with_listener_shutdown<F>(listener: TcpListener, shutdown: F) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    grpc::serve_with_listener_shutdown(listener, shutdown).await
}
