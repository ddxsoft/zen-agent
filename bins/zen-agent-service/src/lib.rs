pub mod approval_expiry;
pub mod config;
#[cfg(feature = "edition-personal")]
pub mod document_delivery;
pub mod feishu_callback_bridge;
pub mod grpc;
pub mod history_evidence;
#[cfg(feature = "edition-team")]
pub mod http;
#[cfg(feature = "test-support")]
pub mod integration_test;
pub mod knowledge_feedback;
mod knowledge_feedback_rpc;
pub mod knowledge_policy;
pub mod logging;
pub mod memory_retrieval;
#[cfg(feature = "edition-personal")]
pub mod mobile;
#[cfg(feature = "edition-personal")]
pub mod workbench;
#[cfg(feature = "edition-personal")]
pub mod workbench_mcp;
#[cfg(feature = "edition-personal")]
pub mod workbench_skills;
#[cfg(feature = "edition-personal")]
pub mod workbench_web_search;
#[cfg(feature = "edition-personal")]
pub mod workbench_zenkb;
#[cfg(not(feature = "edition-personal"))]
pub mod mobile {
    //! Minimal host process lock and shutdown lifecycle when `edition-personal` is disabled.
    use crate::{config::ResolvedServiceConfig, grpc::ControlPlaneGrpc};
    use anyhow::Result;
    use std::{fs::File, path::Path, time::Duration};

    pub struct ProfileOwner {
        _file: File,
    }
    impl ProfileOwner {
        pub fn acquire(profile: &Path) -> Result<Self> {
            std::fs::create_dir_all(profile)?;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(profile.join("service-owner.lock"))?;
            file.try_lock()
                .map_err(|_| anyhow::anyhow!("profile_in_use"))?;
            Ok(Self { _file: file })
        }
    }

    pub(crate) fn ensure_personal_mobile_disabled(config: &ResolvedServiceConfig) -> Result<()> {
        if !crate::team_auth::team_mode(config)? && config.mobile_http.is_some() {
            anyhow::bail!(
                "personal mobile_http requires the `edition-personal` feature; use zen-personal"
            );
        }
        if config.local_workbench.is_some() {
            anyhow::bail!("workbench.team_edition_denied");
        }
        Ok(())
    }

    pub struct ServiceComposition {
        grpc: ControlPlaneGrpc,
        grace: Duration,
        deadline: std::sync::Mutex<Option<tokio::time::Instant>>,
        _profile_owner: ProfileOwner,
    }
    impl ServiceComposition {
        pub(crate) async fn prepare_access_store(
            config: &ResolvedServiceConfig,
        ) -> Result<Option<()>> {
            ensure_personal_mobile_disabled(config)?;
            Ok(None)
        }
        pub(crate) async fn from_grpc(
            config: &ResolvedServiceConfig,
            grpc: ControlPlaneGrpc,
            profile_owner: ProfileOwner,
            _prepared_store: Option<()>,
        ) -> Result<Self> {
            ensure_personal_mobile_disabled(config)?;
            Ok(Self {
                grpc,
                grace: Duration::from_secs(30),
                deadline: std::sync::Mutex::new(None),
                _profile_owner: profile_owner,
            })
        }
        pub(crate) fn ready(&self) {}
        pub(crate) fn stop_ingress(&self) {
            self.shutdown_deadline();
            if let Some(gate) = self.grpc.shared_app().tool_execution_gate() {
                gate.close();
            }
        }
        pub(crate) fn shutdown_deadline(&self) -> tokio::time::Instant {
            *self
                .deadline
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_or_insert_with(|| tokio::time::Instant::now() + self.grace)
        }
        pub(crate) async fn drain_mobile(&self) -> Result<()> {
            self.stop_ingress();
            let deadline = self.shutdown_deadline();
            match tokio::time::timeout_at(
                deadline,
                self.grpc.shared_app().close_mcp_process_sessions(),
            )
            .await
            {
                Ok(result) => result?,
                Err(_) => tracing::warn!(reason_code = "mcp.shutdown.timeout"),
            }
            Ok(())
        }
        pub(crate) async fn finish(&mut self) -> Result<()> {
            Ok(())
        }
    }

    pub async fn shutdown_signal() {
        #[cfg(unix)]
        {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("install SIGTERM handler");
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}
pub mod scheduler;
pub mod secret_backend;
#[cfg(feature = "edition-team")]
pub mod team_admin;
#[cfg(feature = "edition-team")]
pub mod team_auth;
#[cfg(not(feature = "edition-team"))]
pub mod team_auth {
    //! Minimal fail-closed auth mode guard when `edition-team` is disabled (`zen-personal`).
    use crate::config::ResolvedServiceConfig;
    use anyhow::{ensure, Result};
    use std::{
        future::Future,
        pin::Pin,
        sync::Arc,
        task::{Context, Poll},
    };
    use tower::{Layer, Service};
    use zen_agent_core::AuthMode;
    use zen_agent_proto::control::*;

    pub fn team_mode(config: &ResolvedServiceConfig) -> Result<bool> {
        let auth = config
            .auth
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("auth.mode must be explicitly configured"))?;
        ensure!(
            config.bind_address.ip().is_loopback(),
            "service requires protected loopback transport"
        );
        match auth.mode {
            AuthMode::TeamEnforced => Ok(true),
            AuthMode::LocalDevSingleUser => {
                ensure!(config.feishu.is_none(), "Feishu requires team_enforced");
                Ok(false)
            }
        }
    }

    #[derive(Clone)]
    pub(crate) struct TeamTokenHash(#[allow(dead_code)] pub(crate) String);
    impl TeamTokenHash {
        pub(crate) async fn require_current(
            &self,
            _store: &zen_agent_adapters::SqliteRuntimeStateStore,
            _actor: &zen_agent_domain::ActorContext,
        ) -> Result<()> {
            anyhow::bail!("team_enforced mode requires the `edition-team` feature; use zen-team")
        }
    }

    #[derive(Clone)]
    pub struct TeamIngress {
        pub(crate) workspace_files: Option<Arc<zen_agent_app::workspace::WorkspaceService>>,
        pub(crate) active_prompt_tasks: Arc<
            tokio::sync::Mutex<
                std::collections::HashMap<
                    uuid::Uuid,
                    std::collections::HashMap<String, tokio::task::AbortHandle>,
                >,
            >,
        >,
    }

    impl TeamIngress {
        pub(crate) async fn from_config(
            config: &ResolvedServiceConfig,
            _store: zen_agent_adapters::SqliteRuntimeStateStore,
        ) -> Result<Self> {
            if team_mode(config)? {
                anyhow::bail!(
                    "team_enforced mode requires the `edition-team` feature; use zen-team"
                );
            }
            Ok(Self {
                workspace_files: None,
                active_prompt_tasks: Default::default(),
            })
        }
        pub fn team_enforced(&self) -> bool {
            false
        }
        pub fn with_governance_app(self, _app: zen_agent_app::ZenAgentApp) -> Self {
            self
        }
        pub fn with_provider_state(self, _state: crate::grpc::SwitchableChatModel) -> Self {
            self
        }
        pub fn with_shutdown_token(self, _token: tokio_util::sync::CancellationToken) -> Self {
            self
        }
        pub fn with_grpc_authority(self, _authority: String) -> Self {
            self
        }
        pub fn set_data_ready(&self, _ready: bool) {}
    }

    #[derive(Clone)]
    pub struct TeamGrpcLayer(pub TeamIngress);

    #[derive(Clone)]
    pub struct TeamGrpcService<S> {
        inner: S,
    }

    impl<S> Layer<S> for TeamGrpcLayer {
        type Service = TeamGrpcService<S>;
        fn layer(&self, inner: S) -> Self::Service {
            TeamGrpcService { inner }
        }
    }

    impl<S> Service<http::Request<tonic::body::BoxBody>> for TeamGrpcService<S>
    where
        S: Service<
                http::Request<tonic::body::BoxBody>,
                Response = http::Response<tonic::body::BoxBody>,
            > + Clone
            + Send
            + 'static,
        S::Future: Send + 'static,
        S::Error: Send + 'static,
    {
        type Response = S::Response;
        type Error = S::Error;
        type Future =
            Pin<Box<dyn Future<Output = std::result::Result<Self::Response, Self::Error>> + Send>>;
        fn poll_ready(
            &mut self,
            cx: &mut Context<'_>,
        ) -> Poll<std::result::Result<(), Self::Error>> {
            self.inner.poll_ready(cx)
        }
        fn call(&mut self, request: http::Request<tonic::body::BoxBody>) -> Self::Future {
            let replacement = self.inner.clone();
            let mut inner = std::mem::replace(&mut self.inner, replacement);
            Box::pin(async move { inner.call(request).await })
        }
    }

    #[tonic::async_trait]
    impl team_auth_control_server::TeamAuthControl for TeamIngress {
        async fn start_device_login(
            &self,
            _request: tonic::Request<StartDeviceLoginRequest>,
        ) -> std::result::Result<tonic::Response<StartDeviceLoginReply>, tonic::Status> {
            Err(tonic::Status::unimplemented(
                "team auth requires edition-team",
            ))
        }
        async fn poll_device_login(
            &self,
            _request: tonic::Request<PollDeviceLoginRequest>,
        ) -> std::result::Result<tonic::Response<PollDeviceLoginReply>, tonic::Status> {
            Err(tonic::Status::unimplemented(
                "team auth requires edition-team",
            ))
        }
        async fn who_am_i(
            &self,
            _request: tonic::Request<TeamWhoAmIRequest>,
        ) -> std::result::Result<tonic::Response<TeamWhoAmIReply>, tonic::Status> {
            Err(tonic::Status::unimplemented(
                "team auth requires edition-team",
            ))
        }
        async fn revoke_current_token(
            &self,
            _request: tonic::Request<RevokeCurrentTokenRequest>,
        ) -> std::result::Result<tonic::Response<RevokeCurrentTokenReply>, tonic::Status> {
            Err(tonic::Status::unimplemented(
                "team auth requires edition-team",
            ))
        }
    }
}
#[cfg(feature = "edition-team")]
pub mod team_deployment;
#[cfg(feature = "edition-team")]
pub mod team_governance;
#[cfg(feature = "edition-team")]
mod team_management;
#[cfg(all(test, feature = "edition-team"))]
mod team_management_tests;
#[cfg(feature = "edition-team")]
mod team_sessions;
#[cfg(feature = "edition-team")]
mod team_skills;
#[cfg(feature = "edition-team")]
mod team_web;
#[cfg(all(test, feature = "edition-team"))]
mod team_web_tests;
mod web_retrieval;
#[cfg(feature = "edition-team")]
mod workspace_files;

use anyhow::Result;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use tokio::net::TcpListener;
use zen_agent_core::initialize_workspace_local_profile;

use crate::config::ResolvedChatModelConfig;
use crate::config::ResolvedServiceConfig;

/// Offline, read-only gate: no schema migration, authentication bootstrap or listeners.
pub async fn inspect_team_open_gate(
    database_url: &str,
) -> Result<zen_agent_adapters::TeamOpenGateReport> {
    zen_agent_adapters::SqliteRuntimeStateStore::inspect_team_open_gate(
        &grpc::sqlite_database_path(database_url)?,
    )
    .await
}

pub async fn run(addr: SocketAddr) -> Result<()> {
    run_with_config(ResolvedServiceConfig {
        feishu: None,
        auth: Some(zen_agent_core::AuthProfileConfig::local_dev()),
        mobile_http: None,
        local_workbench: None,
        web_retrieval: None,
        subagents: Default::default(),
        bind_address: addr,
        database_url: config::default_database_url(),
        profile_dir: config::default_profile_dir(),
        workspace_root: std::env::current_dir()?,
        sandbox: None,
        approval: None,
        scheduler: config::default_scheduler_config(),
        background_scheduler_enabled: config::default_background_scheduler_enabled(),
        background_scheduler_tick_interval_ms:
            config::default_background_scheduler_tick_interval_ms(),
        channel_delivery_ticker_enabled: config::default_channel_delivery_ticker_enabled(),
        channel_delivery_tick_interval_ms: config::default_channel_delivery_tick_interval_ms(),
        channel_delivery_tick_batch_limit: config::default_channel_delivery_tick_batch_limit(),
        channel_delivery_ticker_adapter_ids: config::default_channel_delivery_ticker_adapter_ids(),
        channel_delivery_worker_lease_enabled:
            config::default_channel_delivery_worker_lease_enabled(),
        channel_delivery_worker_lease_ttl_ms: config::default_channel_delivery_worker_lease_ttl_ms(
        ),
        channel_delivery_worker_holder_id: config::default_channel_delivery_worker_holder_id(),
        channel_streaming: config::ResolvedChannelStreamingConfig {
            enabled: config::default_channel_streaming_enabled(),
            stream_update_interval_ms: config::default_channel_stream_update_interval_ms(),
            stream_min_chars_delta: config::default_channel_stream_min_chars_delta(),
            edit_failure_threshold: config::default_channel_stream_edit_failure_threshold(),
        },
        memory_deposition_policy: Default::default(),
        semantic_memory: Default::default(),
        history_evidence: Default::default(),
        knowledge_feedback: Default::default(),
        max_model_tool_turns: config::default_max_model_tool_turns(),
        session_tool_budget: None,
        plan_mode_default: false,
        skill_discovery_tools_enabled: true,
        skill_daily_use_ui_enabled: true,
        skill_proposal_creation_enabled: true,
        session_skill_prompt_inheritance_enabled: true,
        session_skill_cleanup_enabled: true,
        session_skill_cleanup_interval_secs: 60,
        session_skill_proposal_retention_secs: 604_800,
        session_skill_cleanup_batch_limit: 100,
        llm_compaction_policy: Default::default(),
        llm_compaction_breaker_policy: Default::default(),
        calibration_rollout_policy: None,
        semantic_fold_runtime_config: Default::default(),
        chat_model: ResolvedChatModelConfig::stub_default(),
    })
    .await
}

pub async fn run_with_config(config: ResolvedServiceConfig) -> Result<()> {
    let listener = TcpListener::bind(config.bind_address).await?;
    run_with_listener_config_shutdown(listener, config, mobile::shutdown_signal()).await
}

pub async fn run_with_listener_config_shutdown<F>(
    listener: TcpListener,
    config: ResolvedServiceConfig,
    shutdown: F,
) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let local_addr = listener.local_addr()?;
    tracing::info!(
        %local_addr,
        profile_dir = %config.profile_dir.display(),
        "serving zen-agent control-plane"
    );
    grpc::serve_with_listener_shutdown_and_config(listener, config, shutdown).await
}

pub fn initialize_profile(root_dir: Option<&Path>) -> Result<zen_agent_core::LocalProfileLayout> {
    let root = root_dir.unwrap_or_else(|| Path::new("."));
    initialize_workspace_local_profile(root)
}

pub fn initialize_personal_profile(
    root_dir: Option<&Path>,
) -> Result<zen_agent_core::LocalProfileLayout> {
    let root = root_dir.unwrap_or_else(|| Path::new("."));
    zen_agent_core::personal_profile::initialize_personal_profile(root)
}

pub async fn run_with_listener_shutdown<F>(listener: TcpListener, shutdown: F) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    run_with_listener_config_shutdown(
        listener,
        ResolvedServiceConfig {
            feishu: None,
            auth: Some(zen_agent_core::AuthProfileConfig::local_dev()),
            mobile_http: None,
            local_workbench: None,
            web_retrieval: None,
            subagents: Default::default(),
            bind_address: "127.0.0.1:0".parse().expect("valid addr"),
            database_url: config::default_database_url(),
            profile_dir: config::default_profile_dir(),
            workspace_root: std::env::current_dir()?,
            sandbox: None,
            approval: None,
            scheduler: config::default_scheduler_config(),
            background_scheduler_enabled: config::default_background_scheduler_enabled(),
            background_scheduler_tick_interval_ms:
                config::default_background_scheduler_tick_interval_ms(),
            channel_delivery_ticker_enabled: config::default_channel_delivery_ticker_enabled(),
            channel_delivery_tick_interval_ms: config::default_channel_delivery_tick_interval_ms(),
            channel_delivery_tick_batch_limit: config::default_channel_delivery_tick_batch_limit(),
            channel_delivery_ticker_adapter_ids:
                config::default_channel_delivery_ticker_adapter_ids(),
            channel_delivery_worker_lease_enabled:
                config::default_channel_delivery_worker_lease_enabled(),
            channel_delivery_worker_lease_ttl_ms:
                config::default_channel_delivery_worker_lease_ttl_ms(),
            channel_delivery_worker_holder_id: config::default_channel_delivery_worker_holder_id(),
            channel_streaming: config::ResolvedChannelStreamingConfig {
                enabled: config::default_channel_streaming_enabled(),
                stream_update_interval_ms: config::default_channel_stream_update_interval_ms(),
                stream_min_chars_delta: config::default_channel_stream_min_chars_delta(),
                edit_failure_threshold: config::default_channel_stream_edit_failure_threshold(),
            },
            memory_deposition_policy: Default::default(),
            semantic_memory: Default::default(),
            history_evidence: Default::default(),
            knowledge_feedback: Default::default(),
            max_model_tool_turns: config::default_max_model_tool_turns(),
            session_tool_budget: None,
            plan_mode_default: false,
            skill_discovery_tools_enabled: true,
            skill_daily_use_ui_enabled: true,
            skill_proposal_creation_enabled: true,
            session_skill_prompt_inheritance_enabled: true,
            session_skill_cleanup_enabled: true,
            session_skill_cleanup_interval_secs: 60,
            session_skill_proposal_retention_secs: 604_800,
            session_skill_cleanup_batch_limit: 100,
            llm_compaction_policy: Default::default(),
            llm_compaction_breaker_policy: Default::default(),
            calibration_rollout_policy: None,
            semantic_fold_runtime_config: Default::default(),
            chat_model: ResolvedChatModelConfig::stub_default(),
        },
        shutdown,
    )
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
    run_with_listener_shutdown_database_url_workspace_root(
        listener,
        database_url,
        std::env::current_dir()?,
        shutdown,
    )
    .await
}

pub async fn run_with_listener_shutdown_database_url_workspace_root<F>(
    listener: TcpListener,
    database_url: String,
    workspace_root: PathBuf,
    shutdown: F,
) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    grpc::serve_with_listener_shutdown_and_config(
        listener,
        ResolvedServiceConfig {
            feishu: None,
            auth: Some(zen_agent_core::AuthProfileConfig::local_dev()),
            mobile_http: None,
            local_workbench: None,
            web_retrieval: None,
            subagents: Default::default(),
            bind_address: "127.0.0.1:0".parse().expect("valid addr"),
            database_url,
            profile_dir: config::default_profile_dir(),
            workspace_root,
            sandbox: None,
            approval: None,
            scheduler: config::default_scheduler_config(),
            background_scheduler_enabled: config::default_background_scheduler_enabled(),
            background_scheduler_tick_interval_ms:
                config::default_background_scheduler_tick_interval_ms(),
            channel_delivery_ticker_enabled: config::default_channel_delivery_ticker_enabled(),
            channel_delivery_tick_interval_ms: config::default_channel_delivery_tick_interval_ms(),
            channel_delivery_tick_batch_limit: config::default_channel_delivery_tick_batch_limit(),
            channel_delivery_ticker_adapter_ids:
                config::default_channel_delivery_ticker_adapter_ids(),
            channel_delivery_worker_lease_enabled:
                config::default_channel_delivery_worker_lease_enabled(),
            channel_delivery_worker_lease_ttl_ms:
                config::default_channel_delivery_worker_lease_ttl_ms(),
            channel_delivery_worker_holder_id: config::default_channel_delivery_worker_holder_id(),
            channel_streaming: config::ResolvedChannelStreamingConfig {
                enabled: config::default_channel_streaming_enabled(),
                stream_update_interval_ms: config::default_channel_stream_update_interval_ms(),
                stream_min_chars_delta: config::default_channel_stream_min_chars_delta(),
                edit_failure_threshold: config::default_channel_stream_edit_failure_threshold(),
            },
            memory_deposition_policy: Default::default(),
            semantic_memory: Default::default(),
            history_evidence: Default::default(),
            knowledge_feedback: Default::default(),
            max_model_tool_turns: config::default_max_model_tool_turns(),
            session_tool_budget: None,
            plan_mode_default: false,
            skill_discovery_tools_enabled: true,
            skill_daily_use_ui_enabled: true,
            skill_proposal_creation_enabled: true,
            session_skill_prompt_inheritance_enabled: true,
            session_skill_cleanup_enabled: true,
            session_skill_cleanup_interval_secs: 60,
            session_skill_proposal_retention_secs: 604_800,
            session_skill_cleanup_batch_limit: 100,
            llm_compaction_policy: Default::default(),
            llm_compaction_breaker_policy: Default::default(),
            calibration_rollout_policy: None,
            semantic_fold_runtime_config: Default::default(),
            chat_model: ResolvedChatModelConfig::stub_default(),
        },
        shutdown,
    )
    .await
}
#[cfg(feature = "edition-team")]
pub mod repository;

/// Default explicit stack size for service entrypoints so debug builds on
/// Windows (1 MiB default main stack) never overflow while polling `serve`.
pub const DEFAULT_SERVICE_STACK_BYTES: usize = 16 * 1024 * 1024;

/// Workbench approvals resume the model loop on spawned Tokio workers.
/// The outer service thread's stack reservation does not extend to them.
pub fn workbench_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(DEFAULT_SERVICE_STACK_BYTES)
        .build()
}

#[cfg(all(test, windows))]
#[test]
fn workbench_worker_has_service_stack() {
    let runtime = workbench_runtime().unwrap();
    let reserved = runtime.block_on(async {
        tokio::spawn(async {
            extern "system" {
                fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
            }
            let (mut low, mut high) = (0, 0);
            // SAFETY: both out pointers refer to live, aligned usize values.
            unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
            high - low
        })
        .await
        .unwrap()
    });
    assert!(
        reserved >= DEFAULT_SERVICE_STACK_BYTES,
        "worker stack: {reserved}"
    );
}

/// Runs a service entrypoint closure on a dedicated thread with
/// [`DEFAULT_SERVICE_STACK_BYTES`] stack space.
pub fn run_on_service_thread<F, T>(thread_name: &str, f: F) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    std::thread::Builder::new()
        .name(thread_name.to_owned())
        .stack_size(DEFAULT_SERVICE_STACK_BYTES)
        .spawn(f)
        .expect("service thread")
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

/// Zero-dependency HTTP liveness probe shared across service editions and
/// container `HEALTHCHECK` commands.
pub async fn run_healthcheck(address: &str, path: &str, host: Option<&str>) -> Result<()> {
    run_healthcheck_with_profile(Some(address), path, host, None).await
}

/// Zero-dependency HTTP liveness probe that can auto-derive the target listen
/// address and expected `Host` authority from `service.json` (via `--profile-dir`,
/// `ZEN_AGENT_PROFILE_DIR`, `/etc/zen-agent`, or `./.zen-agent`) so container
/// `HEALTHCHECK` succeeds under strict `auth.public_origin` Host validation.
pub async fn run_healthcheck_with_profile(
    address: Option<&str>,
    path: &str,
    host: Option<&str>,
    profile_dir: Option<&Path>,
) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let (target_address, host_header) = resolve_healthcheck_target(address, host, profile_dir);
    let mut stream = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::net::TcpStream::connect(&target_address),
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
        "healthcheck failed against `{target_address}` (Host: `{host_header}`): `{status_line}` (set --host or ZEN_AGENT_HEALTHCHECK_HOST if auth.public_origin differs)"
    );
    Ok(())
}

fn resolve_healthcheck_target(
    explicit_address: Option<&str>,
    explicit_host: Option<&str>,
    explicit_profile_dir: Option<&Path>,
) -> (String, String) {
    let (profile_address, profile_host) = discover_healthcheck_profile_hints(explicit_profile_dir);
    let address = std::env::var("ZEN_AGENT_HEALTHCHECK_ADDRESS")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| explicit_address.map(str::to_owned))
        .or(profile_address)
        .unwrap_or_else(|| "127.0.0.1:8089".to_owned());
    let host_header = explicit_host
        .map(str::to_owned)
        .or_else(|| {
            std::env::var("ZEN_AGENT_HEALTHCHECK_HOST")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .or(profile_host)
        .unwrap_or_else(|| address.clone());
    (address, host_header)
}

fn discover_healthcheck_profile_hints(
    explicit_profile_dir: Option<&Path>,
) -> (Option<String>, Option<String>) {
    let mut candidates = Vec::new();
    if let Some(dir) = explicit_profile_dir {
        candidates.push(dir.to_path_buf());
    } else {
        if let Some(env_dir) = std::env::var_os("ZEN_AGENT_PROFILE_DIR") {
            let dir = PathBuf::from(env_dir);
            if !dir.as_os_str().is_empty() {
                candidates.push(dir);
            }
        }
        candidates.push(PathBuf::from(
            zen_agent_core::team_profile::DEFAULT_TEAM_CONFIG_DIR,
        ));
        candidates.push(PathBuf::from(
            zen_agent_core::personal_profile::DEFAULT_PERSONAL_PROFILE_DIR_NAME,
        ));
    }

    for dir in candidates {
        let config_path = dir.join("service.json");
        let Ok(Some(profile)) = zen_agent_core::load_service_profile_config(&config_path) else {
            continue;
        };
        let listen_addr = profile
            .auth
            .as_ref()
            .filter(|auth| auth.mode == zen_agent_core::AuthMode::TeamEnforced)
            .map(|auth| auth.listen_address.clone())
            .filter(|addr| !addr.trim().is_empty())
            .or_else(|| {
                profile
                    .mobile_http
                    .as_ref()
                    .map(|mobile| mobile.listen_address.clone())
                    .filter(|addr| !addr.trim().is_empty())
            });
        let origin_url = profile
            .auth
            .as_ref()
            .and_then(|auth| auth.public_origin.as_deref())
            .or_else(|| {
                profile
                    .feishu
                    .as_ref()
                    .and_then(|feishu| feishu.login.as_ref())
                    .map(|login| login.redirect_uri.as_str())
            })
            .or_else(|| {
                profile
                    .mobile_http
                    .as_ref()
                    .map(|mobile| mobile.public_base_url.as_str())
            });
        let authority = origin_url.and_then(extract_url_authority);
        return (listen_addr, authority);
    }
    (None, None)
}

fn extract_url_authority(raw_url: &str) -> Option<String> {
    let parsed = url::Url::parse(raw_url).ok()?;
    let host = parsed.host_str()?;
    Some(match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

#[cfg(test)]
mod healthcheck_tests {
    use super::*;

    #[test]
    fn healthcheck_derives_host_authority_and_listen_address_from_team_profile() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("service.json"),
            r#"{
  "bind_address": "127.0.0.1:50051",
  "auth": {
    "mode": "team_enforced",
    "listen_address": "127.0.0.1:18089",
    "public_origin": "https://zen.internal.example.com:8443"
  },
  "chat_model": { "provider": "stub" }
}"#,
        )
        .unwrap();

        let (addr, host) = resolve_healthcheck_target(None, None, Some(dir.path()));
        assert_eq!(addr, "127.0.0.1:18089");
        assert_eq!(host, "zen.internal.example.com:8443");

        let (addr_override, host_override) = resolve_healthcheck_target(
            Some("127.0.0.1:9999"),
            Some("override.example.com"),
            Some(dir.path()),
        );
        assert_eq!(addr_override, "127.0.0.1:9999");
        assert_eq!(host_override, "override.example.com");
    }

    #[cfg(feature = "edition-team")]
    #[tokio::test]
    async fn healthcheck_with_profile_succeeds_against_strict_team_host_guard() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("healthcheck.sqlite3");
        let store = std::sync::Arc::new(
            zen_agent_adapters::SqliteRuntimeStateStore::connect(&format!(
                "sqlite://{}",
                db.display()
            ))
            .await?,
        );
        let ingress = crate::team_auth::TeamIngress::authentication_only_with_origin(
            None,
            Some("https://zen.internal.example.com"),
            store,
            None,
        )
        .await?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let bound = listener.local_addr()?;
        std::fs::write(
            dir.path().join("service.json"),
            format!(
                r#"{{
  "bind_address": "127.0.0.1:50051",
  "auth": {{
    "mode": "team_enforced",
    "listen_address": "{bound}",
    "public_origin": "https://zen.internal.example.com"
  }},
  "chat_model": {{ "provider": "stub" }}
}}"#
            ),
        )?;
        let app = crate::team_auth::router(ingress);
        let server = tokio::spawn(async move { axum::serve(listener, app).await });

        run_healthcheck_with_profile(None, "/health/live", None, Some(dir.path())).await?;
        assert!(
            run_healthcheck_with_profile(
                Some(&bound.to_string()),
                "/health/live",
                Some("localhost"),
                Some(dir.path()),
            )
            .await
            .is_err(),
            "explicit wrong Host must still fail closed with 403"
        );
        server.abort();
        Ok(())
    }
}
