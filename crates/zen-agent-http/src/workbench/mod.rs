use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    middleware,
    routing::{get, post, put},
    Router,
};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use zeroize::Zeroizing;
use zen_agent_app::ZenAgentApp;

pub type WorkbenchEventNotifier = Arc<
    dyn Fn() -> tokio::sync::broadcast::Receiver<zen_agent_adapters::RuntimeEventNotice>
        + Send
        + Sync,
>;

pub mod auth;
pub mod error;
pub mod events;
pub mod sessions;
#[cfg(test)]
pub(crate) mod test_support;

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
    pub(crate) max_sse_connections: usize,
    pub(crate) shutdown: CancellationToken,
    pub(crate) tasks: TaskTracker,
    pub(crate) active_turns: Arc<Mutex<HashSet<String>>>,
    pub(crate) event_notifier: Option<WorkbenchEventNotifier>,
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
            max_sse_connections: config.max_sse_connections,
            shutdown: CancellationToken::new(),
            tasks: TaskTracker::new(),
            active_turns: Arc::new(Mutex::new(HashSet::new())),
            event_notifier: None,
        }
    }

    pub fn with_event_notifier(mut self, notifier: WorkbenchEventNotifier) -> Self {
        self.event_notifier = Some(notifier);
        self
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
        .route("/api/workbench/v1/capabilities", get(sessions::capabilities))
        .route(
            "/api/workbench/v1/sessions",
            get(sessions::list).post(sessions::create),
        )
        .route("/api/workbench/v1/sessions/:id", get(sessions::get))
        .route(
            "/api/workbench/v1/sessions/:id/transcript",
            get(sessions::transcript),
        )
        .route(
            "/api/workbench/v1/sessions/:id/turns",
            post(sessions::submit_turn),
        )
        .route(
            "/api/workbench/v1/sessions/:id/turns/:turn_id/cancel",
            post(sessions::cancel_turn),
        )
        .route(
            "/api/workbench/v1/sessions/:id/interrupt",
            post(sessions::interrupt_session),
        )
        .route(
            "/api/workbench/v1/sessions/:id/plan-mode",
            put(sessions::set_plan_mode),
        )
        .route(
            "/api/workbench/v1/sessions/:id/events",
            get(events::stream_session_events),
        )
        .fallback(error::not_found)
        .layer(middleware::from_fn_with_state(state.clone(), auth::authorize))
        .with_state(state)
}
