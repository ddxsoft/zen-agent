pub mod approval_expiry;
pub mod config;
pub mod document_delivery;
pub mod feishu_callback_bridge;
pub mod grpc;
pub mod history_evidence;
pub mod http;
#[cfg(feature = "test-support")]
pub mod integration_test;
pub mod knowledge_feedback;
mod knowledge_feedback_rpc;
pub mod knowledge_policy;
pub mod logging;
pub mod memory_retrieval;
pub mod mobile;
pub mod scheduler;
pub mod secret_backend;
pub mod team_admin;
pub mod team_auth;
pub mod team_deployment;
pub mod team_governance;
mod team_management;
#[cfg(test)]
mod team_management_tests;
mod team_sessions;
mod team_web;
#[cfg(test)]
mod team_web_tests;
mod web_retrieval;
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
        web_retrieval: None,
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
            web_retrieval: None,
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
            web_retrieval: None,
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
pub mod repository;

/// Default explicit stack size for service entrypoints so debug builds on
/// Windows (1 MiB default main stack) never overflow while polling `serve`.
pub const DEFAULT_SERVICE_STACK_BYTES: usize = 16 * 1024 * 1024;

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
