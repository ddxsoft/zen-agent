use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const PROFILE_DIR_NAME: &str = ".zen-agent";
const STATE_DB_NAME: &str = "state.sqlite3";
const SERVICE_CONFIG_NAME: &str = "service.json";
const CLIENT_CONFIG_NAME: &str = "client.json";
const DEFAULT_BIND_ADDRESS: &str = "127.0.0.1:50051";
const DEFAULT_SERVICE_ENDPOINT: &str = "http://127.0.0.1:50051";
const DEFAULT_CHAT_MODEL_PROVIDER: &str = "stub";
const DEFAULT_CHAT_MODEL_API_KEY_ENV: &str = "OPENAI_API_KEY";
const DEFAULT_CHAT_MODEL_TIMEOUT_SECS: u64 = 30;
pub const DEFAULT_PROFILE_MAX_CONTEXT_UNITS: u32 = 128_000;
const DEFAULT_BACKGROUND_SCHEDULER_ENABLED: bool = true;
const DEFAULT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS: u64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityName {
    Streaming,
    ToolCalls,
    MaxContext,
}

impl CapabilityName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::ToolCalls => "tool_calls",
            Self::MaxContext => "max_context",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySupportState {
    Supported,
    Unsupported,
    Unknown,
}

impl CapabilitySupportState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::Unsupported => "unsupported",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsupportedCapabilityReason {
    ProviderUnsupported,
    ModelUnsupported,
    NotConfigured,
    Unknown,
}

impl UnsupportedCapabilityReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProviderUnsupported => "provider_unsupported",
            Self::ModelUnsupported => "model_unsupported",
            Self::NotConfigured => "not_configured",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalProfileLayout {
    pub profile_dir: PathBuf,
    pub state_db_path: PathBuf,
    pub service_config_path: PathBuf,
    pub client_config_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProfileConfig {
    pub bind_address: String,
    pub database_url: Option<String>,
    pub workspace_root: Option<String>,
    pub background_scheduler: Option<BackgroundSchedulerProfileConfig>,
    #[serde(default)]
    pub scheduler: Option<SchedulerProfileConfig>,
    #[serde(default)]
    pub channel_delivery_ticker: Option<ChannelDeliveryTickerProfileConfig>,
    #[serde(default)]
    pub channel_streaming: Option<ChannelStreamingProfileConfig>,
    #[serde(default)]
    pub memory_deposition: Option<MemoryDepositionProfileConfig>,
    /// Max model↔tool iterations per Chat turn. Omit to use the runtime default (8).
    #[serde(default)]
    pub max_model_tool_turns: Option<usize>,
    /// Optional LLM compaction policy. Omit to keep default-disabled deterministic path.
    #[serde(default)]
    pub llm_compaction: Option<LlmCompactionProfileConfig>,
    /// Optional breaker tuning for LLM compaction attempts.
    #[serde(default)]
    pub llm_compaction_breaker: Option<LlmCompactionBreakerProfileConfig>,
    /// Optional semantic frontier fold canary. Omit to keep it disabled.
    #[serde(default)]
    pub semantic_fold: Option<SemanticFoldProfileConfig>,
    /// Explicit calibration rollout override. Omit to remain diagnostics-only.
    #[serde(default)]
    pub calibration_rollout: Option<zen_agent_domain::CalibrationRolloutPolicy>,
    pub chat_model: ChatModelProfileConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct SemanticFoldProfileConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub kill_switch: bool,
    #[serde(default)]
    pub workspace_allowlist: Vec<String>,
    #[serde(default)]
    pub routes: Vec<SemanticFoldRouteProfileConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticFoldRouteProfileConfig {
    pub route_id: String,
    pub provider: String,
    pub model: String,
    pub data_processing_policy_id: String,
    pub data_processing_policy_revision: u16,
}

impl SemanticFoldProfileConfig {
    pub fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if self.workspace_allowlist.is_empty() || self.routes.is_empty() {
            anyhow::bail!("enabled semantic_fold requires workspace and route allowlists");
        }
        let mut workspaces = BTreeSet::new();
        for workspace in &self.workspace_allowlist {
            validate_exact_semantic_value("workspace", workspace)?;
            if !workspaces.insert(workspace) {
                anyhow::bail!("semantic_fold workspace allowlist contains duplicates");
            }
        }
        let mut routes = BTreeSet::new();
        for route in &self.routes {
            validate_exact_semantic_value("route_id", &route.route_id)?;
            validate_exact_semantic_value("provider", &route.provider)?;
            validate_exact_semantic_value("model", &route.model)?;
            validate_exact_semantic_value(
                "data_processing_policy_id",
                &route.data_processing_policy_id,
            )?;
            if route.data_processing_policy_revision != 1 {
                anyhow::bail!("semantic_fold data processing policy revision must be 1");
            }
            if !routes.insert(route) {
                anyhow::bail!("semantic_fold route allowlist contains duplicates");
            }
        }
        Ok(())
    }
}

fn validate_exact_semantic_value(label: &str, value: &str) -> Result<()> {
    if value.is_empty()
        || value.trim() != value
        || value.chars().any(char::is_control)
        || value.contains('*')
        || value.contains('?')
        || value.contains('[')
        || value.contains(']')
    {
        anyhow::bail!("semantic_fold {label} must be an exact non-blank value");
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmCompactionProfileConfig {
    pub enabled: bool,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub max_input_units: Option<u32>,
    #[serde(default)]
    pub max_output_units: Option<u32>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub min_pressure_state: Option<String>,
    #[serde(default)]
    pub fallback: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmCompactionBreakerProfileConfig {
    #[serde(default)]
    pub failure_threshold: Option<u32>,
    #[serde(default)]
    pub open_cooldown_seconds: Option<u64>,
    #[serde(default)]
    pub max_attempt_cost_micros: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelStreamingProfileConfig {
    pub enabled: Option<bool>,
    pub stream_update_interval_ms: Option<u64>,
    pub stream_min_chars_delta: Option<usize>,
    pub edit_failure_threshold: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryDepositionProfileConfig {
    pub enabled: bool,
    pub archivist_mode: String,
    pub preset: String,
    #[serde(default)]
    pub thresholds: Option<MemoryArchivistThresholdProfileConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryArchivistThresholdProfileConfig {
    pub enabled: bool,
    #[serde(default)]
    pub turn_count: Option<u32>,
    #[serde(default)]
    pub tool_call_count: Option<u32>,
    #[serde(default)]
    pub context_pressure_basis_points: Option<u16>,
    #[serde(default)]
    pub max_source_events: Option<u32>,
    #[serde(default)]
    pub max_candidates: Option<u32>,
    #[serde(default)]
    pub max_preview_chars: Option<u32>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundSchedulerProfileConfig {
    pub enabled: Option<bool>,
    pub tick_interval_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SchedulerWorkerProfileConfig {
    pub enabled: Option<bool>,
    pub interval_ms: Option<u64>,
    pub batch_limit: Option<usize>,
    pub max_concurrency: Option<usize>,
    pub lease_ttl_ms: Option<u64>,
    pub execution_timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct StewardshipSchedulerProfileConfig {
    pub enabled: Option<bool>,
    #[serde(default)]
    pub triggers: SchedulerWorkerProfileConfig,
    #[serde(default)]
    pub automations: SchedulerWorkerProfileConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SchedulerRetryProfileConfig {
    pub max_attempts: Option<u32>,
    pub base_delay_ms: Option<u64>,
    pub max_delay_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SchedulerProfileConfig {
    pub enabled: Option<bool>,
    pub holder_id: Option<String>,
    pub shutdown_grace_ms: Option<u64>,
    #[serde(default)]
    pub background_jobs: SchedulerWorkerProfileConfig,
    #[serde(default)]
    pub stewardship: StewardshipSchedulerProfileConfig,
    #[serde(default)]
    pub retry: SchedulerRetryProfileConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDeliveryTickerProfileConfig {
    pub enabled: Option<bool>,
    pub tick_interval_ms: Option<u64>,
    pub batch_limit: Option<usize>,
    #[serde(default)]
    pub adapter_ids: Vec<String>,
    #[serde(default)]
    pub lease_enabled: Option<bool>,
    #[serde(default)]
    pub lease_ttl_ms: Option<u64>,
    #[serde(default)]
    pub holder_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCapabilityProfileConfig {
    pub streaming: bool,
    pub tool_calls: bool,
    pub max_context_units: Option<u32>,
    pub unsupported_feature_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitySupportProfileConfig {
    pub supported: Option<bool>,
    pub unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProfileEntry {
    pub model: String,
    pub display_name: String,
    pub max_context_units: Option<u32>,
    pub supports_tools: bool,
    pub supports_streaming: bool,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub stream_idle_timeout_secs: Option<u64>,
    #[serde(default)]
    pub tool_calls_unsupported_reason: Option<String>,
    #[serde(default)]
    pub streaming_unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatModelProfileConfig {
    pub provider: String,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub api_key_env: Option<String>,
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub stream_idle_timeout_secs: Option<u64>,
    #[serde(default)]
    pub reliability: Option<ChatModelReliabilityProfileConfig>,
    #[serde(default)]
    pub tool_name_policy: Option<String>,
    #[serde(default)]
    pub capabilities: Option<ProviderCapabilityProfileConfig>,
    #[serde(default)]
    pub models: Vec<ModelProfileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientProfileConfig {
    pub service_endpoint: String,
}

impl LocalProfileLayout {
    pub fn workspace_local(root: impl AsRef<Path>) -> Self {
        let profile_dir = root.as_ref().join(PROFILE_DIR_NAME);
        Self::from_profile_dir(profile_dir)
    }

    pub fn from_profile_dir(profile_dir: impl AsRef<Path>) -> Self {
        let profile_dir = profile_dir.as_ref().to_path_buf();
        Self {
            state_db_path: profile_dir.join(STATE_DB_NAME),
            service_config_path: profile_dir.join(SERVICE_CONFIG_NAME),
            client_config_path: profile_dir.join(CLIENT_CONFIG_NAME),
            profile_dir,
        }
    }

    pub fn database_url(&self) -> String {
        let normalized = self.state_db_path.to_string_lossy().replace('\\', "/");
        format!("sqlite://{normalized}")
    }

    pub fn skills_dir(&self) -> PathBuf {
        self.profile_dir.join("skills")
    }
}

pub fn initialize_workspace_local_profile(root: impl AsRef<Path>) -> Result<LocalProfileLayout> {
    let layout = LocalProfileLayout::workspace_local(root);
    fs::create_dir_all(&layout.profile_dir)?;
    fs::create_dir_all(layout.skills_dir())?;

    write_json_if_missing(
        &layout.service_config_path,
        &ServiceProfileConfig {
            bind_address: DEFAULT_BIND_ADDRESS.to_owned(),
            database_url: None,
            workspace_root: None,
            background_scheduler: None,
            scheduler: Some(SchedulerProfileConfig {
                enabled: Some(true),
                holder_id: None,
                shutdown_grace_ms: Some(5_000),
                background_jobs: SchedulerWorkerProfileConfig {
                    enabled: Some(DEFAULT_BACKGROUND_SCHEDULER_ENABLED),
                    interval_ms: Some(DEFAULT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS),
                    batch_limit: Some(100),
                    max_concurrency: Some(1),
                    lease_ttl_ms: Some(30_000),
                    execution_timeout_ms: Some(300_000),
                },
                stewardship: StewardshipSchedulerProfileConfig {
                    enabled: Some(false),
                    triggers: SchedulerWorkerProfileConfig {
                        enabled: Some(true),
                        interval_ms: Some(1_000),
                        batch_limit: Some(20),
                        max_concurrency: Some(1),
                        lease_ttl_ms: Some(30_000),
                        execution_timeout_ms: Some(300_000),
                    },
                    automations: SchedulerWorkerProfileConfig {
                        enabled: Some(true),
                        interval_ms: Some(1_000),
                        batch_limit: Some(20),
                        max_concurrency: Some(1),
                        lease_ttl_ms: Some(30_000),
                        execution_timeout_ms: Some(300_000),
                    },
                },
                retry: SchedulerRetryProfileConfig {
                    max_attempts: Some(3),
                    base_delay_ms: Some(5_000),
                    max_delay_ms: Some(300_000),
                },
            }),
            channel_delivery_ticker: None,
            channel_streaming: None,
            memory_deposition: None,
            max_model_tool_turns: None,
            llm_compaction: None,
            llm_compaction_breaker: None,
            semantic_fold: None,
            calibration_rollout: None,
            chat_model: ChatModelProfileConfig {
                provider: DEFAULT_CHAT_MODEL_PROVIDER.to_owned(),
                base_url: None,
                model: None,
                api_key_env: Some(DEFAULT_CHAT_MODEL_API_KEY_ENV.to_owned()),
                timeout_secs: Some(DEFAULT_CHAT_MODEL_TIMEOUT_SECS),
                stream_idle_timeout_secs: Some(DEFAULT_CHAT_MODEL_TIMEOUT_SECS),
                reliability: None,
                tool_name_policy: None,
                capabilities: Some(ProviderCapabilityProfileConfig {
                    streaming: true,
                    tool_calls: true,
                    max_context_units: Some(DEFAULT_PROFILE_MAX_CONTEXT_UNITS),
                    unsupported_feature_reason: None,
                }),
                models: vec![ModelProfileEntry {
                    model: "stub".to_owned(),
                    display_name: "Stub".to_owned(),
                    max_context_units: Some(DEFAULT_PROFILE_MAX_CONTEXT_UNITS),
                    supports_tools: true,
                    supports_streaming: true,
                    timeout_secs: None,
                    stream_idle_timeout_secs: None,
                    tool_calls_unsupported_reason: None,
                    streaming_unsupported_reason: None,
                }],
            },
        },
    )?;
    write_json_if_missing(
        &layout.client_config_path,
        &ClientProfileConfig {
            service_endpoint: DEFAULT_SERVICE_ENDPOINT.to_owned(),
        },
    )?;

    Ok(layout)
}

pub fn load_service_profile_config(path: &Path) -> Result<Option<ServiceProfileConfig>> {
    load_optional_json(path)
}

pub fn load_client_profile_config(path: &Path) -> Result<Option<ClientProfileConfig>> {
    load_optional_json(path)
}

fn write_json_if_missing<T>(path: &Path, value: &T) -> Result<()>
where
    T: Serialize,
{
    if path.exists() {
        return Ok(());
    }

    let payload = serde_json::to_vec_pretty(value)?;
    fs::write(path, payload)?;
    Ok(())
}

fn load_optional_json<T>(path: &Path) -> Result<Option<T>>
where
    T: for<'de> Deserialize<'de>,
{
    if !path.exists() {
        return Ok(None);
    }

    let raw = fs::read_to_string(path)?;
    if raw.trim().is_empty() {
        return Ok(None);
    }

    Ok(Some(serde_json::from_str(&raw)?))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ChatModelReliabilityProfileConfig {
    pub transient_recovery_enabled: Option<bool>,
    pub max_attempts_per_provider: Option<u32>,
    pub max_total_attempts: Option<u32>,
    pub base_delay_ms: Option<u64>,
    pub max_delay_ms: Option<u64>,
    #[serde(default = "default_client_rebuild_after_failures")]
    pub client_rebuild_after_failures: Option<u32>,
    #[serde(default)]
    pub fallback: FallbackProfileConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FallbackProfileConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub routes: Vec<FallbackRouteProfileConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FallbackRouteProfileConfig {
    pub provider: String,
    pub base_url: Option<String>,
    pub model: String,
    pub api_key_env: String,
    pub timeout_secs: Option<u64>,
    pub stream_idle_timeout_secs: Option<u64>,
}

fn default_client_rebuild_after_failures() -> Option<u32> {
    Some(2)
}
