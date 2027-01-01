use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{
    middleware,
    routing::{any, delete, get, post, put},
    Router,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use zen_agent_app::{LocalWorkbenchTokenVerifier, ZenAgentApp};

pub type WorkbenchEventNotifier = Arc<
    dyn Fn() -> tokio::sync::broadcast::Receiver<zen_agent_adapters::RuntimeEventNotice>
        + Send
        + Sync,
>;

pub mod approvals;
pub mod auth;
pub mod error;
pub mod events;
pub mod files;
pub mod mcp;
pub mod mcp_config;
pub mod memories;
pub mod ops;
pub mod providers;
pub mod sessions;
pub mod skills;
pub mod skills_config;
pub mod static_assets;
#[cfg(test)]
pub(crate) mod test_support;
pub mod web_search;
pub mod zenkb;

/// Authoritative list of operations
/// exposed under `/api/workbench/v1/*`. Verified 1:1 against
/// `docs/contracts/workbench-v1.openapi.json` by `workbench_openapi_parity_test`.
pub const WORKBENCH_V1_OPERATIONS: &[(&str, &str)] = &[
    ("GET", "/api/workbench/v1/capabilities"),
    ("GET", "/api/workbench/v1/sessions"),
    ("POST", "/api/workbench/v1/sessions"),
    ("GET", "/api/workbench/v1/sessions/:id"),
    ("GET", "/api/workbench/v1/sessions/:id/context"),
    ("GET", "/api/workbench/v1/sessions/:id/transcript"),
    ("POST", "/api/workbench/v1/sessions/:id/turns"),
    (
        "POST",
        "/api/workbench/v1/sessions/:id/turns/:turn_id/cancel",
    ),
    ("POST", "/api/workbench/v1/sessions/:id/interrupt"),
    ("PUT", "/api/workbench/v1/sessions/:id/plan-mode"),
    ("GET", "/api/workbench/v1/sessions/:id/events"),
    ("GET", "/api/workbench/v1/sessions/:id/approvals"),
    ("GET", "/api/workbench/v1/approvals/:approval_id"),
    ("GET", "/api/workbench/v1/approvals/remembered"),
    ("DELETE", "/api/workbench/v1/approvals/remembered/:id"),
    ("POST", "/api/workbench/v1/approvals/:approval_id/respond"),
    ("GET", "/api/workbench/v1/sessions/:id/interaction"),
    (
        "POST",
        "/api/workbench/v1/sessions/:id/interaction/:interaction_id/resolve",
    ),
    ("GET", "/api/workbench/v1/skills/catalog"),
    ("GET", "/api/workbench/v1/sessions/:id/skills"),
    ("POST", "/api/workbench/v1/sessions/:id/skills/prepare"),
    ("POST", "/api/workbench/v1/sessions/:id/skills/confirm"),
    ("PUT", "/api/workbench/v1/sessions/:id/skills/stage"),
    (
        "DELETE",
        "/api/workbench/v1/sessions/:id/skills/:skill_name",
    ),
    ("GET", "/api/workbench/v1/mcp/servers"),
    ("GET", "/api/workbench/v1/mcp/servers/:server_id/config"),
    ("PUT", "/api/workbench/v1/mcp/servers/:server_id/config"),
    ("DELETE", "/api/workbench/v1/mcp/servers/:server_id/config"),
    ("POST", "/api/workbench/v1/mcp/servers/:server_id/check"),
    ("DELETE", "/api/workbench/v1/mcp/servers/:server_id/grants"),
    (
        "DELETE",
        "/api/workbench/v1/mcp/servers/:server_id/grants/:tool_name",
    ),
    ("GET", "/api/workbench/v1/mcp/grants"),
    ("GET", "/api/workbench/v1/programs"),
    ("GET", "/api/workbench/v1/programs/runs"),
    ("GET", "/api/workbench/v1/sessions/:id/shell-runs"),
    (
        "POST",
        "/api/workbench/v1/sessions/:id/shell-runs/:handle_id/cancel",
    ),
    (
        "GET",
        "/api/workbench/v1/sessions/:id/output-artifacts/:artifact_id",
    ),
    ("GET", "/api/workbench/v1/ops/metrics"),
    ("GET", "/api/workbench/v1/ops/execpolicy"),
    ("GET", "/api/workbench/v1/provider/status"),
    ("GET", "/api/workbench/v1/provider/models"),
    ("PUT", "/api/workbench/v1/provider/model"),
    ("GET", "/api/workbench/v1/provider/profiles"),
    ("PUT", "/api/workbench/v1/provider/profiles/:profile_name"),
    (
        "DELETE",
        "/api/workbench/v1/provider/profiles/:profile_name",
    ),
    (
        "POST",
        "/api/workbench/v1/provider/profiles/:profile_name/test",
    ),
    ("PUT", "/api/workbench/v1/provider/profile"),
    ("GET", "/api/workbench/v1/config/zenkb"),
    ("PUT", "/api/workbench/v1/config/zenkb"),
    ("POST", "/api/workbench/v1/config/zenkb/test"),
    ("GET", "/api/workbench/v1/config/zenkb/collections"),
    ("GET", "/api/workbench/v1/config/web-search"),
    ("PUT", "/api/workbench/v1/config/web-search"),
    ("POST", "/api/workbench/v1/config/web-search/test"),
    ("GET", "/api/workbench/v1/config/skills"),
    ("PUT", "/api/workbench/v1/config/skills"),
    ("GET", "/api/workbench/v1/sessions/:id/files"),
    ("GET", "/api/workbench/v1/sessions/:id/files/content"),
    ("GET", "/api/workbench/v1/sessions/:id/files/search"),
    ("GET", "/api/workbench/v1/memories"),
    ("POST", "/api/workbench/v1/memories"),
    ("POST", "/api/workbench/v1/memories/recall"),
    ("DELETE", "/api/workbench/v1/memories/:memory_id"),
];

#[derive(Debug, Clone)]
pub struct WorkbenchConfig {
    pub listen_address: SocketAddr,
    pub allowed_origins: Vec<String>,
    pub static_dir: Option<PathBuf>,
    pub max_sse_connections: usize,
}

pub(crate) enum TrackedAbort {
    Pending,
    Active(tokio::task::AbortHandle),
}

pub(crate) struct TrackedAbortGuard {
    state: WorkbenchState,
    key: String,
}

impl Drop for TrackedAbortGuard {
    fn drop(&mut self) {
        self.state.forget_abort(&self.key);
    }
}

#[derive(Clone)]
pub struct WorkbenchState {
    pub(crate) app: ZenAgentApp,
    pub(crate) session_context_read: bool,
    pub(crate) listen_address: SocketAddr,
    pub(crate) allowed_origins: Vec<String>,
    pub(crate) static_dir: Option<PathBuf>,
    pub(crate) token_verifier: Arc<LocalWorkbenchTokenVerifier>,
    pub(crate) sse_permits: Arc<Semaphore>,
    pub(crate) max_sse_connections: usize,
    pub(crate) shutdown: CancellationToken,
    pub(crate) tasks: TaskTracker,
    pub(crate) active_turns: Arc<Mutex<HashSet<String>>>,
    pub(crate) in_flight_mcp_checks: Arc<Mutex<HashSet<String>>>,
    pub(crate) turn_aborts: Arc<Mutex<HashMap<String, TrackedAbort>>>,
    /// Workbench-created session titles are process-local display metadata.
    pub(crate) session_titles: Arc<Mutex<HashMap<String, String>>>,
    pub(crate) event_notifier: Option<WorkbenchEventNotifier>,
    pub(crate) provider_control: Option<Arc<dyn providers::WorkbenchProviderControlPort>>,
    pub(crate) zenkb_control: Option<Arc<dyn zenkb::WorkbenchZenKbControlPort>>,
    pub(crate) web_search_control: Option<Arc<dyn web_search::WorkbenchWebSearchControlPort>>,
    pub(crate) skills_control: Option<Arc<dyn skills_config::WorkbenchSkillsControlPort>>,
    pub(crate) mcp_config_control: Option<Arc<dyn mcp_config::WorkbenchMcpConfigControlPort>>,
}

impl WorkbenchState {
    pub fn new(
        app: ZenAgentApp,
        config: WorkbenchConfig,
        bootstrap_token: impl Into<String>,
    ) -> Self {
        let token = zeroize::Zeroizing::new(bootstrap_token.into());
        let token_verifier = LocalWorkbenchTokenVerifier::new(token.as_str())
            .expect("workbench bootstrap token must be non-empty and whitespace-free");
        let sse_permits = config.max_sse_connections.max(1);
        Self {
            app,
            session_context_read: true,
            listen_address: config.listen_address,
            allowed_origins: config.allowed_origins,
            static_dir: config.static_dir,
            token_verifier: Arc::new(token_verifier),
            sse_permits: Arc::new(Semaphore::new(sse_permits)),
            max_sse_connections: sse_permits,
            shutdown: CancellationToken::new(),
            tasks: TaskTracker::new(),
            active_turns: Arc::new(Mutex::new(HashSet::new())),
            in_flight_mcp_checks: Arc::new(Mutex::new(HashSet::new())),
            turn_aborts: Arc::new(Mutex::new(HashMap::new())),
            session_titles: Arc::new(Mutex::new(HashMap::new())),
            event_notifier: None,
            provider_control: None,
            zenkb_control: None,
            web_search_control: None,
            skills_control: None,
            mcp_config_control: None,
        }
    }

    pub fn with_session_context_read(mut self, enabled: bool) -> Self {
        self.session_context_read = enabled;
        self
    }

    pub fn with_event_notifier(mut self, notifier: WorkbenchEventNotifier) -> Self {
        self.event_notifier = Some(notifier);
        self
    }

    pub fn with_provider_control(
        mut self,
        port: Arc<dyn providers::WorkbenchProviderControlPort>,
    ) -> Self {
        self.provider_control = Some(port);
        self
    }

    pub fn with_zenkb_control(mut self, port: Arc<dyn zenkb::WorkbenchZenKbControlPort>) -> Self {
        self.zenkb_control = Some(port);
        self
    }

    pub fn with_web_search_control(
        mut self,
        port: Arc<dyn web_search::WorkbenchWebSearchControlPort>,
    ) -> Self {
        self.web_search_control = Some(port);
        self
    }

    pub fn with_skills_control(
        mut self,
        port: Arc<dyn skills_config::WorkbenchSkillsControlPort>,
    ) -> Self {
        self.skills_control = Some(port);
        self
    }

    pub fn with_mcp_config_control(
        mut self,
        port: Arc<dyn mcp_config::WorkbenchMcpConfigControlPort>,
    ) -> Self {
        self.mcp_config_control = Some(port);
        self
    }

    pub fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }

    pub(crate) fn reserve_abort(&self, key: String) -> TrackedAbortGuard {
        self.turn_aborts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.clone(), TrackedAbort::Pending);
        TrackedAbortGuard {
            state: self.clone(),
            key,
        }
    }

    pub(crate) fn bind_abort(&self, key: &str, abort_handle: tokio::task::AbortHandle) {
        let mut aborts = self
            .turn_aborts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(slot) = aborts.get_mut(key) {
            if matches!(slot, TrackedAbort::Pending) {
                *slot = TrackedAbort::Active(abort_handle);
            }
        }
    }

    pub(crate) fn forget_abort(&self, key: &str) {
        self.turn_aborts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }

    pub async fn shutdown_and_drain(&self) {
        self.shutdown.cancel();
        let mut active_sessions: HashSet<String> = self
            .active_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect();
        active_sessions.extend(self.app.active_turn_session_ids());
        if !active_sessions.is_empty() {
            let cancellations = active_sessions.into_iter().map(|session_id| {
                let app = self.app.clone();
                async move {
                    let _ = tokio::time::timeout(
                        Duration::from_secs(2),
                        app.session().cancel_active_session_turn(
                            session_id.clone(),
                            "service shutting down".to_owned(),
                            format!("workbench-shutdown-cancel-{session_id}"),
                        ),
                    )
                    .await;
                }
            });
            let _ = tokio::time::timeout(
                Duration::from_secs(3),
                futures::future::join_all(cancellations),
            )
            .await;
        }
        self.tasks.close();
        if tokio::time::timeout(Duration::from_secs(5), self.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!(
                reason_code = "workbench.shutdown_drain_timeout",
                "aborting remaining workbench tasks during shutdown"
            );
            let aborts: Vec<_> = self
                .turn_aborts
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .drain()
                .filter_map(|(_, entry)| match entry {
                    TrackedAbort::Active(abort) => Some(abort),
                    TrackedAbort::Pending => None,
                })
                .collect();
            for abort in aborts {
                abort.abort();
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), self.tasks.wait()).await;
        }
    }
}

pub fn router(state: WorkbenchState) -> Router {
    let api_router = Router::<WorkbenchState>::new()
        .route(
            "/api/workbench/v1/capabilities",
            get(sessions::capabilities),
        )
        .route(
            "/api/workbench/v1/sessions",
            get(sessions::list).post(sessions::create),
        )
        .route("/api/workbench/v1/sessions/:id", get(sessions::get))
        .route(
            "/api/workbench/v1/sessions/:id/context",
            get(sessions::context),
        )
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
        .route(
            "/api/workbench/v1/sessions/:id/approvals",
            get(approvals::list_session_approvals),
        )
        .route(
            "/api/workbench/v1/approvals/:approval_id",
            get(approvals::get_approval),
        )
        .route(
            "/api/workbench/v1/approvals/remembered",
            get(approvals::list_remembered_approvals),
        )
        .route(
            "/api/workbench/v1/approvals/remembered/:id",
            delete(approvals::revoke_remembered_approval),
        )
        .route(
            "/api/workbench/v1/approvals/:approval_id/respond",
            post(approvals::respond_approval),
        )
        .route(
            "/api/workbench/v1/sessions/:id/interaction",
            get(approvals::get_pending_interaction),
        )
        .route(
            "/api/workbench/v1/sessions/:id/interaction/:interaction_id/resolve",
            post(approvals::resolve_interaction),
        )
        .route("/api/workbench/v1/skills/catalog", get(skills::catalog))
        .route(
            "/api/workbench/v1/sessions/:id/skills",
            get(skills::list_session_skills),
        )
        .route(
            "/api/workbench/v1/sessions/:id/skills/prepare",
            post(skills::prepare_skill),
        )
        .route(
            "/api/workbench/v1/sessions/:id/skills/confirm",
            post(skills::confirm_skill),
        )
        .route(
            "/api/workbench/v1/sessions/:id/skills/stage",
            put(skills::set_skill_stage),
        )
        .route(
            "/api/workbench/v1/sessions/:id/skills/:skill_name",
            delete(skills::detach_skill),
        )
        .route("/api/workbench/v1/mcp/servers", get(mcp::list_servers))
        .route(
            "/api/workbench/v1/mcp/servers/:server_id/config",
            get(mcp_config::get_config)
                .put(mcp_config::upsert_config)
                .delete(mcp_config::delete_config),
        )
        .route(
            "/api/workbench/v1/mcp/servers/:server_id/check",
            post(mcp::check_server),
        )
        .route(
            "/api/workbench/v1/mcp/servers/:server_id/grants",
            delete(mcp::revoke_server_grants),
        )
        .route(
            "/api/workbench/v1/mcp/servers/:server_id/grants/:tool_name",
            delete(mcp::revoke_tool_grant),
        )
        .route("/api/workbench/v1/mcp/grants", get(mcp::list_grants))
        .route("/api/workbench/v1/programs", get(ops::list_programs))
        .route(
            "/api/workbench/v1/programs/runs",
            get(ops::list_program_runs),
        )
        .route(
            "/api/workbench/v1/sessions/:id/shell-runs",
            get(ops::list_shell_runs),
        )
        .route(
            "/api/workbench/v1/sessions/:id/shell-runs/:handle_id/cancel",
            post(ops::cancel_shell_run),
        )
        .route(
            "/api/workbench/v1/sessions/:id/output-artifacts/:artifact_id",
            get(ops::read_output_artifact),
        )
        .route("/api/workbench/v1/ops/metrics", get(ops::ops_metrics))
        .route("/api/workbench/v1/ops/execpolicy", get(ops::ops_execpolicy))
        .route(
            "/api/workbench/v1/provider/status",
            get(providers::provider_status),
        )
        .route(
            "/api/workbench/v1/provider/models",
            get(providers::provider_models),
        )
        .route(
            "/api/workbench/v1/provider/model",
            put(providers::switch_model),
        )
        .route(
            "/api/workbench/v1/provider/profiles",
            get(providers::provider_profiles),
        )
        .route(
            "/api/workbench/v1/provider/profiles/:profile_name",
            put(providers::upsert_provider_profile).delete(providers::delete_provider_profile),
        )
        .route(
            "/api/workbench/v1/provider/profiles/:profile_name/test",
            post(providers::test_provider_profile),
        )
        .route(
            "/api/workbench/v1/provider/profile",
            put(providers::switch_provider_profile),
        )
        .route(
            "/api/workbench/v1/config/zenkb",
            get(zenkb::get_config).put(zenkb::update_config),
        )
        .route(
            "/api/workbench/v1/config/zenkb/test",
            post(zenkb::test_config),
        )
        .route(
            "/api/workbench/v1/config/zenkb/collections",
            get(zenkb::list_collections),
        )
        .route(
            "/api/workbench/v1/config/web-search",
            get(web_search::get_config).put(web_search::update_config),
        )
        .route(
            "/api/workbench/v1/config/web-search/test",
            post(web_search::test_config),
        )
        .route(
            "/api/workbench/v1/config/skills",
            get(skills_config::get_config).put(skills_config::update_config),
        )
        .route(
            "/api/workbench/v1/sessions/:id/files",
            get(files::list_files),
        )
        .route(
            "/api/workbench/v1/sessions/:id/files/content",
            get(files::read_file_content),
        )
        .route(
            "/api/workbench/v1/sessions/:id/files/search",
            get(files::search_files),
        )
        .route(
            "/api/workbench/v1/memories",
            get(memories::list_memories).post(memories::remember_memory),
        )
        .route(
            "/api/workbench/v1/memories/recall",
            post(memories::recall_memories),
        )
        .route(
            "/api/workbench/v1/memories/:memory_id",
            delete(memories::delete_memory),
        );

    if state.static_dir.is_some() {
        let protected_api = api_router
            .route("/api", any(error::not_found))
            .route("/api/", any(error::not_found))
            .route("/api/*rest", any(error::not_found))
            .method_not_allowed_fallback(error::method_not_allowed)
            .layer(middleware::from_fn_with_state(
                state.clone(),
                auth::authorize,
            ));
        let static_router = Router::<WorkbenchState>::new()
            .route("/", any(static_assets::serve_static))
            .route("/*path", any(static_assets::serve_static));
        protected_api.merge(static_router).with_state(state)
    } else {
        api_router
            .fallback(error::not_found)
            .method_not_allowed_fallback(error::method_not_allowed)
            .layer(middleware::from_fn_with_state(
                state.clone(),
                auth::authorize,
            ))
            .with_state(state)
    }
}
