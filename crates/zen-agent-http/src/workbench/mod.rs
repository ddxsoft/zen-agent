use std::net::SocketAddr;
use std::sync::Arc;

use axum::{middleware, Router};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use zeroize::Zeroizing;
use zen_agent_app::ZenAgentApp;

pub mod auth;
pub mod error;

#[derive(Debug, Clone)]
pub struct WorkbenchConfig {
    pub listen_address: SocketAddr,
    pub allowed_origins: Vec<String>,
    pub max_sse_connections: usize,
}

#[derive(Clone)]
pub struct WorkbenchState {
    pub(crate) app: ZenAgentApp,
    pub(crate) listen_address: SocketAddr,
    pub(crate) allowed_origins: Vec<String>,
    pub(crate) bootstrap_token: Arc<Zeroizing<String>>,
    pub(crate) sse_permits: Arc<Semaphore>,
    pub(crate) shutdown: CancellationToken,
    pub(crate) tasks: TaskTracker,
}

impl WorkbenchState {
    pub fn new(
        app: ZenAgentApp,
        config: WorkbenchConfig,
        bootstrap_token: impl Into<String>,
    ) -> Self {
        let token = Zeroizing::new(bootstrap_token.into());
        let sse_permits = config.max_sse_connections.max(1);
        Self {
            app,
            listen_address: config.listen_address,
            allowed_origins: config.allowed_origins,
            bootstrap_token: Arc::new(token),
            sse_permits: Arc::new(Semaphore::new(sse_permits)),
            shutdown: CancellationToken::new(),
            tasks: TaskTracker::new(),
        }
    }

    pub fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }

    pub async fn shutdown_and_drain(&self) {
        self.shutdown.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }
}

pub fn router(state: WorkbenchState) -> Router {
    Router::<WorkbenchState>::new()
        .fallback(error::not_found)
        .layer(middleware::from_fn_with_state(state.clone(), auth::authorize))
        .with_state(state)
}
