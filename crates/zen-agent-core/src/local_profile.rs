use crate::SemanticMemoryConfig;
use anyhow::Result;
use serde::de::Error as _;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, ApprovalTtlPolicy, ElevatedOperationKind, ResourceLimits,
};

const PROFILE_DIR_NAME: &str = ".zen-agent";
const STATE_DB_NAME: &str = "state.sqlite3";
const SERVICE_CONFIG_NAME: &str = "service.json";
const CLIENT_CONFIG_NAME: &str = "client.json";
pub const PROGRAMS_CONFIG_FILE_NAME: &str = "programs.toml";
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feishu: Option<FeishuProfileConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthProfileConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mobile_http: Option<MobileHttpProfileConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_workbench: Option<LocalWorkbenchProfileConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_retrieval: Option<WebRetrievalProfileConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents: Option<SubagentProfileConfig>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_memory: Option<SemanticMemoryConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_evidence: Option<crate::HistoryEvidenceConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knowledge_feedback: Option<crate::KnowledgeFeedbackConfig>,
    /// Max model↔tool iterations per Chat turn. Omit to use the runtime default (8).
    #[serde(default)]
    pub max_model_tool_turns: Option<usize>,
    /// Session-scoped tool-call cap. Omit or null for no cap. A positive integer
    /// stops the next tool when consumed units plus the request exceed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_tool_budget: Option<u32>,
    /// When true, new sessions default to read-only Plan Mode until explicitly exited.
    #[serde(default)]
    pub plan_mode_default: bool,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<SandboxProfileConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalProfileConfig>,
    pub chat_model: ChatModelProfileConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SubagentProfileConfig {
    pub enabled: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub research_enabled: bool,
    pub max_children: u32,
    pub max_running: u32,
    pub child_model_steps: u32,
    pub child_wall_clock_secs: u64,
    pub lease_secs: u64,
    pub lease_renew_secs: u64,
    pub wait_hold_secs: u64,
}

impl Default for SubagentProfileConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            research_enabled: false,
            max_children: 4,
            max_running: 2,
            child_model_steps: 4,
            child_wall_clock_secs: 300,
            lease_secs: 30,
            lease_renew_secs: 10,
            wait_hold_secs: 120,
        }
    }
}

impl SubagentProfileConfig {
    pub fn validate_research(&self, web_enabled: bool) -> Result<()> {
        self.validate()?;
        if self.research_enabled {
            anyhow::ensure!(self.enabled, "subagents.research_enabled requires subagents.enabled");
            anyhow::ensure!(web_enabled, "subagents.research_enabled requires web_retrieval.enabled");
            anyhow::ensure!(
                self.max_children >= zen_agent_domain::ResearchBudget::MAX_CHILDREN
                    && self.max_running == zen_agent_domain::ResearchBudget::MAX_CHILDREN,
                "research subagents require max_children >= 2 and max_running = 2"
            );
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        let defaults = Self::default();
        for (name, value, maximum) in [
            ("max_children", u64::from(self.max_children), u64::from(defaults.max_children)),
            ("max_running", u64::from(self.max_running), u64::from(defaults.max_running)),
            ("child_model_steps", u64::from(self.child_model_steps), u64::from(defaults.child_model_steps)),
            ("child_wall_clock_secs", self.child_wall_clock_secs, defaults.child_wall_clock_secs),
            ("lease_secs", self.lease_secs, defaults.lease_secs),
            ("lease_renew_secs", self.lease_renew_secs, defaults.lease_renew_secs),
            ("wait_hold_secs", self.wait_hold_secs, defaults.wait_hold_secs),
        ] {
            anyhow::ensure!((1..=maximum).contains(&value), "subagents.{name} must be between 1 and {maximum}");
        }
        anyhow::ensure!(
            self.lease_renew_secs < self.lease_secs,
            "subagents.lease_renew_secs must be less than subagents.lease_secs"
        );
        Ok(())
    }
}

/// One application/tenant shared by trusted bot callbacks and optional login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeishuProfileConfig {
    pub app_id: String,
    pub tenant_key: String,
    pub app_secret_ref: String,
    pub verification_token_ref: String,
    #[serde(default)]
    pub encrypt_key_ref: Option<String>,
    pub callback_public_url: String,
    #[serde(default = "default_feishu_webhook_listen")]
    pub webhook_listen_addr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<FeishuLoginProfileConfig>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeishuLoginProfileConfig {
    pub redirect_uri: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthProfileConfig {
    #[serde(default)]
    pub mode: AuthMode,
    #[serde(default)]
    pub channel_bridge_secret_ref: String,
    #[serde(default = "default_auth_listen")]
    pub listen_address: String,
    #[serde(default)]
    pub public_origin: Option<String>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    #[default]
    TeamEnforced,
    LocalDevSingleUser,
}
impl AuthProfileConfig {
    pub fn local_dev() -> Self {
        Self {
            mode: AuthMode::LocalDevSingleUser,
            channel_bridge_secret_ref: String::new(),
            listen_address: default_auth_listen(),
            public_origin: None,
        }
    }

    pub fn validated_public_origin(&self) -> Result<Option<String>> {
        self.public_origin
            .as_deref()
            .map(validate_public_origin)
            .transpose()
    }
}

pub fn validate_public_origin(raw: &str) -> Result<String> {
    let url = url::Url::parse(raw)
        .map_err(|_| anyhow::anyhow!("auth.public_origin must be a valid URL"))?;
    let is_https = url.scheme() == "https";
    let is_loopback_http = url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    anyhow::ensure!(
        is_https || is_loopback_http,
        "auth.public_origin must use https (or loopback http for development)"
    );
    anyhow::ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && (url.path().is_empty() || url.path() == "/")
            && !raw.ends_with('/')
            && url.query().is_none()
            && url.fragment().is_none(),
        "auth.public_origin must be a bare origin without path, query, fragment, or credentials"
    );
    Ok(url.origin().ascii_serialization())
}
fn default_auth_listen() -> String {
    "127.0.0.1:8089".into()
}
fn default_feishu_webhook_listen() -> String {
    "127.0.0.1:8088".into()
}
/// References contain environment variable names, never inline credentials.
pub fn validate_env_secret_ref(field: &str, value: &str) -> Result<()> {
    anyhow::ensure!(
        value
            .strip_prefix("env:")
            .is_some_and(|key| !key.is_empty()
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')),
        "{field} must reference env:NAME"
    );
    Ok(())
}
impl FeishuProfileConfig {
    pub fn validate(&self) -> Result<()> {
        zen_agent_domain::ExternalIdentity::feishu(&self.app_id, &self.tenant_key, "validation")?;
        validate_env_secret_ref("feishu.app_secret_ref", &self.app_secret_ref)?;
        validate_env_secret_ref(
            "feishu.verification_token_ref",
            &self.verification_token_ref,
        )?;
        if let Some(reference) = &self.encrypt_key_ref {
            validate_env_secret_ref("feishu.encrypt_key_ref", reference)?;
        }
        self.webhook_path()?;
        let listen: std::net::SocketAddr = self
            .webhook_listen_addr
            .parse()
            .map_err(|_| anyhow::anyhow!("feishu.webhook_listen_addr is invalid"))?;
        anyhow::ensure!(
            listen.ip().is_loopback(),
            "feishu.webhook_listen_addr must be loopback; expose the webhook through the proxy"
        );
        if let Some(login) = &self.login {
            validate_feishu_public_url("feishu.login.redirect_uri", &login.redirect_uri)?;
        }
        Ok(())
    }
    pub fn webhook_path(&self) -> Result<String> {
        Ok(
            validate_feishu_public_url("feishu.callback_public_url", &self.callback_public_url)?
                .path()
                .to_owned(),
        )
    }
}
fn validate_feishu_public_url(field: &str, value: &str) -> Result<url::Url> {
    let url =
        url::Url::parse(value).map_err(|_| anyhow::anyhow!("{field} must be an HTTPS URL"))?;
    anyhow::ensure!(
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.path() != "/",
        "{field} must be an HTTPS endpoint without credentials, query or fragment"
    );
    Ok(url)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobileHttpProfileConfig {
    #[serde(default)]
    pub enabled: bool,
    pub listen_address: String,
    pub public_base_url: String,
    pub identity_file: PathBuf,
    pub bindings_file: PathBuf,
    pub bindings_root: PathBuf,
    pub access_database_path: PathBuf,
    #[serde(default)]
    pub output_presets_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_delivery: Option<DocumentDeliveryProfileConfig>,
    #[serde(default = "mobile_shutdown_grace")]
    pub shutdown_grace_seconds: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalWorkbenchProfileConfig {
    #[serde(default)]
    pub enabled: bool,
    pub listen_address: String,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub static_dir: Option<String>,
    #[serde(default = "default_workbench_max_sse_connections")]
    pub max_sse_connections: usize,
}

fn default_workbench_max_sse_connections() -> usize {
    8
}

fn is_symlink_or_reparse_metadata(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

fn path_contains_sensitive_static_component(path: &Path) -> bool {
    for component in path.components() {
        if let std::path::Component::Normal(segment) = component {
            let lowered = segment.to_string_lossy().to_ascii_lowercase();
            let cleaned = lowered
                .split(':')
                .next()
                .unwrap_or(&lowered)
                .trim_end_matches(['.', ' ']);
            if matches!(cleaned, ".zen-agent" | ".git" | ".ssh") {
                return true;
            }
        }
    }
    zen_agent_domain::is_sensitive_workspace_path(&path.to_string_lossy())
}

fn validate_local_workbench_static_dir_syntax(raw: &str) -> anyhow::Result<()> {
    const MAX_STATIC_DIR_BYTES: usize = 512;
    if raw.is_empty()
        || raw.len() > MAX_STATIC_DIR_BYTES
        || raw.trim().is_empty()
        || raw.trim() != raw
        || raw.chars().any(|ch| ch.is_control())
    {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    if raw.starts_with("\\\\") || raw.starts_with("//") {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    let raw_path = Path::new(raw);
    if !raw_path.is_absolute() && (raw.contains('\\') || raw.contains(':')) {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    for component in raw_path.components() {
        if matches!(component, std::path::Component::ParentDir) {
            anyhow::bail!("workbench.invalid_static_dir");
        }
        if let std::path::Component::Prefix(prefix) = component {
            if !raw_path.is_absolute()
                || matches!(
                    prefix.kind(),
                    std::path::Prefix::UNC(..)
                        | std::path::Prefix::VerbatimUNC(..)
                        | std::path::Prefix::DeviceNS(..)
                )
            {
                anyhow::bail!("workbench.invalid_static_dir");
            }
        }
    }
    if path_contains_sensitive_static_component(raw_path) {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    Ok(())
}

/// Fail-closed validation and canonicalization of `[local_workbench].static_dir`.
pub fn validate_local_workbench_static_dir(
    raw: &str,
    profile_dir: &Path,
) -> anyhow::Result<PathBuf> {
    validate_local_workbench_static_dir_syntax(raw)?;
    let raw_path = Path::new(raw);
    let candidate = if raw_path.is_absolute() {
        let mut cursor = PathBuf::new();
        for component in raw_path.components() {
            cursor.push(component.as_os_str());
            if matches!(component, std::path::Component::Normal(_)) {
                #[cfg(target_os = "macos")]
                if cursor == Path::new("/var") || cursor == Path::new("/tmp") {
                    continue;
                }
                let meta = fs::symlink_metadata(&cursor)
                    .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
                if is_symlink_or_reparse_metadata(&meta) {
                    anyhow::bail!("workbench.invalid_static_dir");
                }
            }
        }
        raw_path.to_path_buf()
    } else {
        let canonical_profile_dir = fs::canonicalize(profile_dir)
            .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
        let base = canonical_profile_dir
            .parent()
            .ok_or_else(|| anyhow::anyhow!("workbench.invalid_static_dir"))?;
        let mut cursor = base.to_path_buf();
        for component in raw_path.components() {
            match component {
                std::path::Component::CurDir => {}
                std::path::Component::Normal(seg) => {
                    cursor.push(seg);
                    let meta = fs::symlink_metadata(&cursor)
                        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
                    if is_symlink_or_reparse_metadata(&meta) {
                        anyhow::bail!("workbench.invalid_static_dir");
                    }
                }
                _ => anyhow::bail!("workbench.invalid_static_dir"),
            }
        }
        cursor
    };

    let dir_meta = fs::symlink_metadata(&candidate)
        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
    if is_symlink_or_reparse_metadata(&dir_meta) || !dir_meta.is_dir() {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    let canonical = fs::canonicalize(&candidate)
        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
    if path_contains_sensitive_static_component(&canonical) {
        anyhow::bail!("workbench.invalid_static_dir");
    }

    let index_path = canonical.join("index.html");
    let index_meta = fs::symlink_metadata(&index_path)
        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
    if is_symlink_or_reparse_metadata(&index_meta) || !index_meta.is_file() {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    let canonical_index = fs::canonicalize(&index_path)
        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
    if !canonical_index.starts_with(&canonical) {
        anyhow::bail!("workbench.invalid_static_dir");
    }

    Ok(canonical)
}

/// Shared fail-closed validation for the local embedded workbench config.
/// Mirrors the service startup checks so offline diagnostics cannot report an
/// insecure or startup-failing configuration as healthy.
pub fn validate_local_workbench_profile(
    configured: &LocalWorkbenchProfileConfig,
    bind_address: Option<std::net::SocketAddr>,
    mobile_http_listen_address: Option<std::net::SocketAddr>,
    profile_dir: Option<&Path>,
) -> anyhow::Result<(std::net::SocketAddr, Vec<String>, Option<PathBuf>)> {
    let listen_address: std::net::SocketAddr = configured
        .listen_address
        .parse()
        .map_err(|_| anyhow::anyhow!("workbench.non_loopback_listen_forbidden"))?;
    if !listen_address.ip().is_loopback() {
        anyhow::bail!("workbench.non_loopback_listen_forbidden");
    }
    let static_dir = match configured.static_dir.as_deref() {
        Some(raw) => match profile_dir {
            Some(dir) => Some(validate_local_workbench_static_dir(raw, dir)?),
            None => {
                validate_local_workbench_static_dir_syntax(raw)?;
                None
            }
        },
        None => None,
    };
    if configured.allowed_origins.len() > 16
        || (configured.allowed_origins.is_empty() && configured.static_dir.is_none())
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    if !(1..=16).contains(&configured.max_sse_connections) {
        anyhow::bail!("workbench.invalid_sse_limit");
    }
    let mut allowed_origins = Vec::new();
    for raw in &configured.allowed_origins {
        let origin = validate_local_workbench_origin(raw)?;
        if !allowed_origins.contains(&origin) {
            allowed_origins.push(origin);
        }
    }
    let port = listen_address.port();
    if port != 0
        && (bind_address.is_some_and(|address| address.port() == port)
            || mobile_http_listen_address.is_some_and(|address| address.port() == port))
    {
        anyhow::bail!("workbench.listen_address_conflict");
    }
    Ok((listen_address, allowed_origins, static_dir))
}

pub fn validate_local_workbench_origin(raw: &str) -> anyhow::Result<String> {
    const MAX_ORIGIN_BYTES: usize = 512;
    if raw.is_empty()
        || raw.len() > MAX_ORIGIN_BYTES
        || raw.trim() != raw
        || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace())
        || raw.contains('*')
        || raw.ends_with('/')
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    let Some((_, authority_and_more)) = raw.split_once("://") else {
        anyhow::bail!("workbench.invalid_allowed_origin");
    };
    if authority_and_more.is_empty()
        || authority_and_more.ends_with(':')
        || authority_and_more.contains(['/', '\\', '?', '#', '@'])
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    let url =
        url::Url::parse(raw).map_err(|_| anyhow::anyhow!("workbench.invalid_allowed_origin"))?;
    let scheme = url.scheme();
    if !matches!(scheme, "http" | "https" | "tauri" | "app")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.path().is_empty() || url.path() == "/")
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    if url.port() == Some(0) {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    let Some(host) = url.host_str() else {
        anyhow::bail!("workbench.invalid_allowed_origin");
    };
    if matches!(scheme, "http" | "https") {
        if !matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
            anyhow::bail!("workbench.invalid_allowed_origin");
        }
    } else if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    let mut origin = format!("{scheme}://{host}");
    if let Some(port) = url.port() {
        origin.push(':');
        origin.push_str(&port.to_string());
    }
    Ok(origin)
}

fn mobile_shutdown_grace() -> u64 {
    30
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DocumentDeliveryProfileConfig {
    pub enabled: bool,
    pub engine_lock_file: PathBuf,
    pub image_id: String,
}
impl DocumentDeliveryProfileConfig {
    pub fn validate(&self) -> Result<()> {
        if self.enabled
            && (self.engine_lock_file.as_os_str().is_empty()
                || self.engine_lock_file.to_string_lossy().contains('\0')
                || !valid_security_digest(&self.image_id))
        {
            anyhow::bail!("document.configuration_invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxFallbackProfile {
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxRouteProfile {
    NativePreferred,
    DockerRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockerPullPolicyProfile {
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockerDaemonProfile {
    LocalOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceMountProfile {
    Policy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkProfile {
    None,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeoutDecisionProfile {
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundApprovalProfile {
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPresetProfile {
    Supervised,
}

pub const DEFAULT_MAX_GLOBAL_SESSIONS: u32 = 16;

fn default_max_global_sessions() -> u32 {
    DEFAULT_MAX_GLOBAL_SESSIONS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxProfileConfig {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_schema_revision: Option<String>,
    pub fallback: SandboxFallbackProfile,
    pub routing: SandboxRoutingProfileConfig,
    #[serde(default = "default_max_global_sessions")]
    pub max_global_sessions: u32,
    pub docker: Option<DockerSandboxProfileConfig>,
    pub windows_native: Option<WindowsNativeSandboxProfileConfig>,
    pub linux_native: Option<LinuxNativeSandboxProfileConfig>,
    pub host_elevation: Option<HostElevationProfileConfig>,
}

impl SandboxProfileConfig {
    /// Cross-platform Docker-free native local sandbox preset for `zen-personal`.
    ///
    /// Keeps untrusted/background/extension routes fail-closed (`docker_required`)
    /// while enabling supervised native local execution for interactive personal turns.
    pub fn default_personal_native() -> Self {
        Self {
            enabled: true,
            security_schema_revision: Some("v0.20.0-m2".to_owned()),
            fallback: SandboxFallbackProfile::Deny,
            routing: SandboxRoutingProfileConfig {
                local_interactive: SandboxRouteProfile::NativePreferred,
                acp: SandboxRouteProfile::NativePreferred,
                channel: SandboxRouteProfile::DockerRequired,
                scheduler: SandboxRouteProfile::DockerRequired,
                untrusted_extension: SandboxRouteProfile::DockerRequired,
                local_executable: SandboxRouteProfile::DockerRequired,
                mcp_stdio: SandboxRouteProfile::DockerRequired,
            },
            max_global_sessions: DEFAULT_MAX_GLOBAL_SESSIONS,
            docker: None,
            windows_native: Some(WindowsNativeSandboxProfileConfig {
                enabled: true,
                restricted_token: true,
                job_object: true,
                kill_process_tree: true,
                network: NetworkProfile::Deny,
                timeout_seconds: 120,
                max_input_bytes: 1_048_576,
                max_output_bytes: 1_048_576,
            }),
            linux_native: Some(LinuxNativeSandboxProfileConfig {
                enabled: true,
                landlock_required: true,
                network_namespace: true,
                resource_limits: true,
                timeout_seconds: 120,
                max_input_bytes: 1_048_576,
                max_output_bytes: 1_048_576,
            }),
            host_elevation: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebRetrievalCacheConfig {
    pub enabled: bool,
    pub max_bytes: u64,
    pub search_ttl_secs: u64,
    pub extract_ttl_secs: u64,
}

impl Default for WebRetrievalCacheConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_bytes: 64 * 1024 * 1024,
            search_ttl_secs: 6 * 60 * 60,
            extract_ttl_secs: 24 * 60 * 60,
        }
    }
}

impl WebRetrievalCacheConfig {
    fn validate(&self) -> Result<()> {
        const MIB: u64 = 1024 * 1024;
        const TTL: std::ops::RangeInclusive<u64> = 60..=7 * 24 * 60 * 60;
        anyhow::ensure!(
            (MIB..=1024 * MIB).contains(&self.max_bytes)
                && TTL.contains(&self.search_ttl_secs)
                && TTL.contains(&self.extract_ttl_secs),
            "web.cache_configuration_invalid"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebSearchRoutingConfig {
    pub primary: zen_agent_domain::WebSearchProvider,
    pub fallback: Option<zen_agent_domain::WebSearchProvider>,
    pub brave_credential_ref: Option<String>,
}

impl Default for WebSearchRoutingConfig {
    fn default() -> Self {
        Self {
            primary: zen_agent_domain::WebSearchProvider::Tavily,
            fallback: None,
            brave_credential_ref: None,
        }
    }
}

impl WebSearchRoutingConfig {
    pub fn uses_brave(&self) -> bool {
        let brave = zen_agent_domain::WebSearchProvider::Brave;
        self.primary == brave || self.fallback == Some(brave)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebRetrievalProfileConfig {
    pub enabled: bool,
    pub provider: String,
    pub credential_ref: String,
    pub allow_advanced: bool,
    pub session_credit_limit: u32,
    pub runtime_credit_limit: u32,
    pub request_timeout_secs: u64,
    pub connect_timeout_secs: u64,
    pub max_response_bytes: u64,
    pub cache: WebRetrievalCacheConfig,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub research_workflow_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_routing: Option<WebSearchRoutingConfig>,
}
impl Default for WebRetrievalProfileConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "tavily".to_owned(),
            credential_ref: String::new(),
            allow_advanced: false,
            session_credit_limit: 20,
            runtime_credit_limit: 200,
            request_timeout_secs: 30,
            connect_timeout_secs: 5,
            max_response_bytes: 2097152,
            cache: WebRetrievalCacheConfig::default(),
            research_workflow_enabled: false,
            search_routing: None,
        }
    }
}
impl WebRetrievalProfileConfig {
    pub fn validate(&self) -> Result<()> {
        self.cache.validate()?;
        if self.provider != "tavily"
            || !(1..=20).contains(&self.session_credit_limit)
            || !(1..=200).contains(&self.runtime_credit_limit)
            || !(1..=30).contains(&self.request_timeout_secs)
            || !(1..=5).contains(&self.connect_timeout_secs)
            || !(1..=2097152).contains(&self.max_response_bytes)
        {
            anyhow::bail!("web.configuration_invalid");
        }
        if self.enabled || !self.credential_ref.is_empty() {
            zen_agent_domain::CredentialReference::new(self.credential_ref.clone())
                .map_err(|_| anyhow::anyhow!("web.configuration_invalid"))?;
        }
        if let Some(route) = &self.search_routing {
            anyhow::ensure!(
                route.fallback != Some(route.primary)
                    && route.uses_brave() == route.brave_credential_ref.is_some(),
                "web.configuration_invalid"
            );
            if let Some(reference) = &route.brave_credential_ref {
                anyhow::ensure!(reference != &self.credential_ref, "web.credential_reference_conflict");
                zen_agent_domain::CredentialReference::new(reference)
                    .map_err(|_| anyhow::anyhow!("web.configuration_invalid"))?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRoutingProfileConfig {
    pub local_interactive: SandboxRouteProfile,
    pub acp: SandboxRouteProfile,
    pub channel: SandboxRouteProfile,
    pub scheduler: SandboxRouteProfile,
    pub untrusted_extension: SandboxRouteProfile,
    pub local_executable: SandboxRouteProfile,
    pub mcp_stdio: SandboxRouteProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DockerSandboxProfileConfig {
    pub enabled: bool,
    pub image: String,
    pub pull_policy: DockerPullPolicyProfile,
    pub daemon: DockerDaemonProfile,
    pub workspace_mount: WorkspaceMountProfile,
    pub read_only_rootfs: bool,
    pub network: NetworkProfile,
    pub memory_mb: u64,
    pub cpu_millis: u32,
    pub pids_limit: u32,
    pub tmpfs_mb: u64,
    pub writable_layer_mb: u64,
    pub scratch_mb: u64,
    pub output_mb: u64,
    pub timeout_seconds: u64,
    pub max_input_bytes: u64,
    pub max_output_bytes: u64,
    pub cap_drop_all: bool,
    pub no_new_privileges: bool,
    pub run_as_non_root: bool,
    pub control: DockerControlProfileConfig,
    pub image_identity: DockerImageIdentityProfileConfig,
    pub container_identity: DockerContainerIdentityProfileConfig,
    pub inode_limits: DockerInodeLimitProfileConfig,
    pub snapshot_max_entries: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DockerControlProfileConfig {
    pub cli_path: String,
    pub cli_trust_root: String,
    #[serde(deserialize_with = "deserialize_unique_string_set")]
    pub allowed_cli_owners: BTreeSet<String>,
    #[serde(deserialize_with = "deserialize_unique_string_set")]
    pub allowed_cli_write_principals: BTreeSet<String>,
    #[serde(deserialize_with = "deserialize_unique_string_set")]
    pub allowed_cli_versions: BTreeSet<String>,
    pub cli_sha256: Option<String>,
    pub endpoint: String,
    #[serde(deserialize_with = "deserialize_unique_string_set")]
    pub allowed_endpoint_owners: BTreeSet<String>,
    #[serde(default)]
    pub windows_pipe_servers: Vec<DockerPipeServerProfileConfig>,
    pub control_timeout_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DockerPipeServerProfileConfig {
    pub executable_path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DockerImageIdentityProfileConfig {
    pub platform: String,
    pub index_digest: Option<String>,
    pub manifest_digest: String,
    pub config_digest: String,
    pub metadata_path: String,
    pub metadata_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DockerContainerIdentityProfileConfig {
    pub uid: u32,
    pub gid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DockerInodeLimitProfileConfig {
    pub tmpfs: u64,
    pub scratch: u64,
    pub output: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowsNativeSandboxProfileConfig {
    pub enabled: bool,
    pub restricted_token: bool,
    pub job_object: bool,
    pub kill_process_tree: bool,
    pub network: NetworkProfile,
    pub timeout_seconds: u64,
    pub max_input_bytes: u64,
    pub max_output_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinuxNativeSandboxProfileConfig {
    pub enabled: bool,
    pub landlock_required: bool,
    pub network_namespace: bool,
    pub resource_limits: bool,
    pub timeout_seconds: u64,
    pub max_input_bytes: u64,
    pub max_output_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostElevationProfileConfig {
    pub enabled: bool,
    pub interactive_only: bool,
    pub approval_scope: ApprovalScope,
    pub allowed_operations: Vec<ElevatedOperationKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalProfileConfig {
    pub enabled: bool,
    pub preset: ApprovalPresetProfile,
    pub request_ttl_seconds: u64,
    pub default_decision_on_timeout: TimeoutDecisionProfile,
    pub allowed_scopes: BTreeSet<ApprovalScope>,
    pub session_grant_ttl_seconds: u64,
    pub exact_rule_grant_ttl_seconds: u64,
    pub require_execution_audit: bool,
    pub background_without_operator: BackgroundApprovalProfile,
    pub risk_rules: ApprovalRiskRulesProfileConfig,
}

impl ApprovalProfileConfig {
    /// Supervised local approval preset for `zen-personal` native shell execution.
    pub fn default_personal_supervised() -> Self {
        Self {
            enabled: true,
            preset: ApprovalPresetProfile::Supervised,
            request_ttl_seconds: 300,
            default_decision_on_timeout: TimeoutDecisionProfile::Deny,
            allowed_scopes: BTreeSet::from([
                ApprovalScope::Once,
                ApprovalScope::Session,
                ApprovalScope::ExactRule,
            ]),
            session_grant_ttl_seconds: 3600,
            exact_rule_grant_ttl_seconds: 3600,
            require_execution_audit: true,
            background_without_operator: BackgroundApprovalProfile::Deny,
            risk_rules: ApprovalRiskRulesProfileConfig {
                read: ApprovalMode::Allow,
                workspace_write: ApprovalMode::Approve,
                process_execute: ApprovalMode::ApproveOnce,
                network: ApprovalMode::ApproveOnce,
                install: ApprovalMode::ApproveOnce,
                destructive: ApprovalMode::ApproveOnce,
                credential_access: ApprovalMode::Deny,
                host_elevation: ApprovalMode::Deny,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRiskRulesProfileConfig {
    pub read: ApprovalMode,
    pub workspace_write: ApprovalMode,
    pub process_execute: ApprovalMode,
    pub network: ApprovalMode,
    pub install: ApprovalMode,
    pub destructive: ApprovalMode,
    pub credential_access: ApprovalMode,
    pub host_elevation: ApprovalMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedSandboxEnablement {
    Enabled,
    DenyProcessExecution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedApprovalEnablement {
    Enabled,
    DenyEffectfulExecution,
}

impl ServiceProfileConfig {
    pub fn validate_security(&self) -> Result<()> {
        if let Some(config) = &self.subagents {
            config.validate_research(self.web_retrieval.as_ref().is_some_and(|web| web.enabled))?;
            if config.research_enabled {
                anyhow::ensure!(self.web_retrieval.as_ref().is_some_and(|web| {
                    web.provider == "tavily"
                        && web.search_routing.as_ref().is_none_or(|route| !route.uses_brave())
                }), "research subagents require fixed Tavily routing");
            }
        }
        if let Some(auth) = &self.auth {
            let listen: std::net::SocketAddr = auth
                .listen_address
                .parse()
                .map_err(|_| anyhow::anyhow!("auth.listen_address is invalid"))?;
            anyhow::ensure!(
                listen.ip().is_loopback(),
                "auth.listen_address must be loopback behind the HTTPS proxy"
            );
            let configured_origin = auth.validated_public_origin()?;
            if auth.mode == AuthMode::LocalDevSingleUser {
                anyhow::ensure!(
                    self.feishu.is_none(),
                    "local_dev_single_user cannot enable Feishu team ingress; use zen-team for Feishu team channel integration"
                );
                let bind: std::net::SocketAddr = self.bind_address.parse()?;
                anyhow::ensure!(
                    bind.ip().is_loopback(),
                    "local_dev_single_user requires loopback"
                );
            }
            if let (Some(origin), Some(login)) = (
                configured_origin.as_deref(),
                self.feishu.as_ref().and_then(|f| f.login.as_ref()),
            ) {
                let redirect_url = url::Url::parse(&login.redirect_uri).map_err(|_| {
                    anyhow::anyhow!("feishu.login.redirect_uri must be a valid URL")
                })?;
                anyhow::ensure!(
                    redirect_url.origin().ascii_serialization() == origin,
                    "auth.public_origin must match feishu.login.redirect_uri origin"
                );
            }
        }
        if let Some(feishu) = &self.feishu {
            feishu.validate()?;
            let auth = self.auth.as_ref().ok_or_else(|| {
                anyhow::anyhow!("auth.channel_bridge_secret_ref is required with feishu")
            })?;
            validate_env_secret_ref(
                "auth.channel_bridge_secret_ref",
                &auth.channel_bridge_secret_ref,
            )?;
        }
        if let Some(semantic) = &self.semantic_memory {
            semantic.validate()?;
        }
        if let Some(document) = self
            .mobile_http
            .as_ref()
            .and_then(|m| m.document_delivery.as_ref())
        {
            document.validate()?;
        }
        if let Some(web) = &self.web_retrieval {
            web.validate()?;
        }
        if let Some(sandbox) = &self.sandbox {
            validate_sandbox_profile(sandbox)?;
        }
        if let Some(approval) = &self.approval {
            validate_approval_profile(approval)?;
        }
        if let Some(workbench) = &self.local_workbench {
            if workbench.enabled {
                if self
                    .auth
                    .as_ref()
                    .is_some_and(|auth| auth.mode == AuthMode::TeamEnforced)
                {
                    anyhow::bail!("workbench.team_edition_denied");
                }
                let bind_address = self.bind_address.parse::<std::net::SocketAddr>().ok();
                let mobile_listen = self
                    .mobile_http
                    .as_ref()
                    .filter(|mobile| mobile.enabled)
                    .and_then(|mobile| mobile.listen_address.parse::<std::net::SocketAddr>().ok());
                validate_local_workbench_profile(workbench, bind_address, mobile_listen, None)?;
            }
        }
        Ok(())
    }

    pub fn resolved_sandbox_enablement(&self) -> ResolvedSandboxEnablement {
        match &self.sandbox {
            Some(profile) if profile.enabled => ResolvedSandboxEnablement::Enabled,
            _ => ResolvedSandboxEnablement::DenyProcessExecution,
        }
    }

    pub fn resolved_approval_enablement(&self) -> ResolvedApprovalEnablement {
        match &self.approval {
            Some(profile) if profile.enabled => ResolvedApprovalEnablement::Enabled,
            _ => ResolvedApprovalEnablement::DenyEffectfulExecution,
        }
    }
}

fn validate_sandbox_profile(profile: &SandboxProfileConfig) -> Result<()> {
    if profile
        .host_elevation
        .as_ref()
        .is_some_and(|elevation| elevation.enabled)
    {
        anyhow::bail!("sandbox.host_elevation.unavailable_v0200");
    }
    if !profile.enabled {
        return Ok(());
    }
    anyhow::ensure!(
        (1..=256).contains(&profile.max_global_sessions),
        "sandbox.max_global_sessions must be within 1..=256"
    );
    if profile.security_schema_revision.as_deref() != Some("v0.20.0-m2") {
        anyhow::bail!("sandbox docker config requires v0.20.0-m2 fields");
    }
    for (name, route) in [
        ("channel", profile.routing.channel),
        ("scheduler", profile.routing.scheduler),
        ("untrusted_extension", profile.routing.untrusted_extension),
        ("local_executable", profile.routing.local_executable),
        ("mcp_stdio", profile.routing.mcp_stdio),
    ] {
        if route != SandboxRouteProfile::DockerRequired {
            anyhow::bail!("sandbox route {name} must require Docker");
        }
    }
    let native_local_enabled = profile.routing.local_interactive
        == SandboxRouteProfile::NativePreferred
        && (profile
            .linux_native
            .as_ref()
            .is_some_and(|linux| linux.enabled)
            || profile
                .windows_native
                .as_ref()
                .is_some_and(|windows| windows.enabled));
    if let Some(docker) = profile.docker.as_ref().filter(|docker| docker.enabled) {
        validate_docker_profile(docker)?;
    } else if !native_local_enabled {
        anyhow::bail!("sandbox routes require an enabled Docker fallback");
    }

    if let Some(windows) = &profile.windows_native {
        if windows.enabled {
            if !windows.restricted_token
                || !windows.job_object
                || !windows.kill_process_tree
                || windows.network != NetworkProfile::Deny
            {
                anyhow::bail!("enabled Windows native sandbox is missing a required control");
            }
            validate_io_bounds(
                windows.timeout_seconds,
                windows.max_input_bytes,
                windows.max_output_bytes,
            )?;
        }
    }
    if let Some(linux) = &profile.linux_native {
        if linux.enabled {
            if !linux.landlock_required || !linux.network_namespace || !linux.resource_limits {
                anyhow::bail!("enabled Linux native sandbox is missing a required control");
            }
            validate_io_bounds(
                linux.timeout_seconds,
                linux.max_input_bytes,
                linux.max_output_bytes,
            )?;
        }
    }
    Ok(())
}

fn validate_docker_profile(profile: &DockerSandboxProfileConfig) -> Result<()> {
    if !immutable_image_reference(&profile.image) {
        anyhow::bail!("Docker image must use an immutable lowercase sha256 digest");
    }
    if profile.network != NetworkProfile::None
        || !profile.read_only_rootfs
        || !profile.cap_drop_all
        || !profile.no_new_privileges
        || !profile.run_as_non_root
    {
        anyhow::bail!("Docker profile disables a required sandbox control");
    }
    let memory_bytes = checked_mib(profile.memory_mb)?;
    let tmpfs_bytes = checked_mib(profile.tmpfs_mb)?;
    let writable_layer_bytes = checked_mib(profile.writable_layer_mb)?;
    let scratch_bytes = checked_mib(profile.scratch_mb)?;
    let output_bytes = checked_mib(profile.output_mb)?;
    let wall_clock_ms = profile
        .timeout_seconds
        .checked_mul(1000)
        .ok_or_else(|| anyhow::anyhow!("Docker timeout overflow"))?;
    ResourceLimits::new(
        profile.cpu_millis,
        memory_bytes,
        profile.pids_limit,
        tmpfs_bytes,
        writable_layer_bytes,
        scratch_bytes,
        output_bytes,
        wall_clock_ms,
        profile.max_input_bytes,
        profile.max_output_bytes,
    )?;
    validate_docker_control(&profile.control)?;
    validate_docker_image_identity(&profile.image, &profile.image_identity)?;
    if profile.container_identity.uid == 0 || profile.container_identity.gid == 0 {
        anyhow::bail!("Docker container identity must be non-root");
    }
    const MAX_INODES: u64 = 10_000_000;
    for value in [
        profile.inode_limits.tmpfs,
        profile.inode_limits.scratch,
        profile.inode_limits.output,
    ] {
        if !(1..=MAX_INODES).contains(&value) {
            anyhow::bail!("Docker inode limit is zero, unbounded, or outside its hard ceiling");
        }
    }
    if !(1..=100_000).contains(&profile.snapshot_max_entries) {
        anyhow::bail!("Docker snapshot entry limit must be within 1..=100000");
    }
    Ok(())
}

impl DockerSandboxProfileConfig {
    pub fn validate(&self) -> Result<()> {
        validate_docker_profile(self)
    }
}

fn validate_docker_control(control: &DockerControlProfileConfig) -> Result<()> {
    if !Path::new(&control.cli_path).is_absolute() || control.cli_path.as_bytes().contains(&0) {
        anyhow::bail!("Docker CLI path must be absolute and contain no NUL");
    }
    if !Path::new(&control.cli_trust_root).is_absolute()
        || control.cli_trust_root.as_bytes().contains(&0)
    {
        anyhow::bail!("Docker CLI trust root must be absolute and contain no NUL");
    }
    if control.allowed_cli_owners.is_empty()
        || control.allowed_cli_write_principals.is_empty()
        || control
            .allowed_cli_owners
            .iter()
            .chain(control.allowed_cli_write_principals.iter())
            .any(|value| !valid_bounded_printable(value, 256))
        || !control
            .allowed_cli_owners
            .is_subset(&control.allowed_cli_write_principals)
    {
        anyhow::bail!("Docker CLI authority principal allowlists are invalid");
    }
    if control.allowed_cli_versions.is_empty()
        || control
            .allowed_cli_versions
            .iter()
            .any(|value| !valid_bounded_printable(value, 128))
    {
        anyhow::bail!("Docker CLI version allowlist is invalid");
    }
    if control
        .cli_sha256
        .as_deref()
        .is_some_and(|value| !valid_sha256_hex(value))
    {
        anyhow::bail!("Docker CLI hash must be 64 lowercase hexadecimal characters");
    }
    if control.allowed_endpoint_owners.is_empty()
        || control
            .allowed_endpoint_owners
            .iter()
            .any(|value| !valid_bounded_printable(value, 256))
    {
        anyhow::bail!("Docker endpoint owner allowlist is invalid");
    }
    if !(1..=60).contains(&control.control_timeout_seconds) {
        anyhow::bail!("Docker control timeout must be within 1..=60 seconds");
    }

    if let Some(path) = control.endpoint.strip_prefix("unix://") {
        if !path.starts_with('/') || path.contains('\0') || !control.windows_pipe_servers.is_empty()
        {
            anyhow::bail!("Docker Unix endpoint is invalid");
        }
    } else if let Some(name) = control.endpoint.strip_prefix("npipe:////./pipe/") {
        if name.is_empty()
            || name.len() > 128
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
            || control.windows_pipe_servers.is_empty()
        {
            anyhow::bail!("Docker named-pipe endpoint is invalid");
        }
    } else {
        anyhow::bail!("Docker endpoint must be a canonical local Unix socket or named pipe");
    }

    let mut servers = BTreeSet::new();
    for server in &control.windows_pipe_servers {
        if !Path::new(&server.executable_path).is_absolute()
            || server.executable_path.as_bytes().contains(&0)
            || !valid_sha256_hex(&server.sha256)
            || !servers.insert((&server.executable_path, &server.sha256))
        {
            anyhow::bail!("Docker named-pipe server allowlist is invalid");
        }
    }
    Ok(())
}

fn validate_docker_image_identity(
    image: &str,
    identity: &DockerImageIdentityProfileConfig,
) -> Result<()> {
    if !identity.platform.starts_with("linux/")
        || !valid_bounded_printable(&identity.platform, 64)
        || identity.platform.len() == "linux/".len()
        || identity.platform[6..].bytes().any(|byte| {
            !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
        })
    {
        anyhow::bail!("Docker image platform must identify a Linux OCI platform");
    }
    if !valid_security_digest(&identity.manifest_digest)
        || !valid_security_digest(&identity.config_digest)
        || identity
            .index_digest
            .as_deref()
            .is_some_and(|value| !valid_security_digest(value))
    {
        anyhow::bail!("Docker image identity digest is invalid");
    }
    let configured_manifest = image
        .rsplit_once('@')
        .map(|(_, digest)| digest)
        .unwrap_or_default();
    let local_image = valid_security_digest(image);
    if (local_image
        && (image != identity.manifest_digest
            || image != identity.config_digest
            || identity.index_digest.is_some()))
        || (!local_image && configured_manifest != identity.manifest_digest)
    {
        anyhow::bail!("Docker image manifest identity does not match image reference");
    }
    if !Path::new(&identity.metadata_path).is_absolute()
        || identity.metadata_path.as_bytes().contains(&0)
        || !valid_sha256_hex(&identity.metadata_sha256)
    {
        anyhow::bail!("Docker image identity metadata path or hash is invalid");
    }
    Ok(())
}

fn valid_bounded_printable(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value.trim() == value
        && value.chars().all(|character| !character.is_control())
}

fn valid_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_security_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(valid_sha256_hex)
}

fn deserialize_unique_string_set<'de, D>(
    deserializer: D,
) -> std::result::Result<BTreeSet<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let values = Vec::<String>::deserialize(deserializer)?;
    let set = values.iter().cloned().collect::<BTreeSet<_>>();
    if set.len() != values.len() {
        return Err(D::Error::custom("allowlist contains duplicate values"));
    }
    Ok(set)
}

fn validate_io_bounds(timeout_seconds: u64, input: u64, output: u64) -> Result<()> {
    let timeout_ms = timeout_seconds
        .checked_mul(1000)
        .ok_or_else(|| anyhow::anyhow!("native timeout overflow"))?;
    if !(1..=86_400_000).contains(&timeout_ms)
        || !(1..=1_048_576).contains(&input)
        || !(1..=16_777_216).contains(&output)
    {
        anyhow::bail!("native sandbox I/O or timeout bound is invalid");
    }
    Ok(())
}

fn checked_mib(value: u64) -> Result<u64> {
    value
        .checked_mul(1024 * 1024)
        .ok_or_else(|| anyhow::anyhow!("sandbox MiB value overflow"))
}

fn immutable_image_reference(value: &str) -> bool {
    if valid_security_digest(value) {
        return true;
    }
    let Some((name, digest)) = value.rsplit_once("@sha256:") else {
        return false;
    };
    valid_oci_repository(name)
        && digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_oci_repository(name: &str) -> bool {
    if name.is_empty() || name.len() > 255 || name.contains('@') {
        return false;
    }
    let components = name.split('/').collect::<Vec<_>>();
    if components.iter().any(|component| component.is_empty()) {
        return false;
    }
    let repository_start = if components.len() > 1
        && (components[0].contains('.')
            || components[0].contains(':')
            || components[0] == "localhost")
    {
        if !valid_registry_component(components[0]) {
            return false;
        }
        1
    } else {
        0
    };
    components[repository_start..]
        .iter()
        .all(|component| valid_repository_component(component))
}

fn valid_registry_component(value: &str) -> bool {
    let (host, port) = match value.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (value, None),
    };
    if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || host.split('.').any(|label| {
            label.is_empty()
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
    {
        return false;
    }
    port.is_none_or(|port| {
        !port.is_empty()
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|value| value != 0)
    })
}

fn valid_repository_component(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || !is_repository_alphanumeric(bytes[0]) {
        return false;
    }
    let mut index = 1;
    while index < bytes.len() {
        if is_repository_alphanumeric(bytes[index]) {
            index += 1;
            continue;
        }
        match bytes[index] {
            b'.' => index += 1,
            b'_' => {
                index += 1;
                if index < bytes.len() && bytes[index] == b'_' {
                    index += 1;
                }
            }
            b'-' => {
                while index < bytes.len() && bytes[index] == b'-' {
                    index += 1;
                }
            }
            _ => return false,
        }
        if index == bytes.len() || !is_repository_alphanumeric(bytes[index]) {
            return false;
        }
    }
    true
}

fn is_repository_alphanumeric(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

fn validate_approval_profile(profile: &ApprovalProfileConfig) -> Result<()> {
    ApprovalTtlPolicy::new(
        profile.request_ttl_seconds,
        profile.session_grant_ttl_seconds,
        profile.exact_rule_grant_ttl_seconds,
    )?;
    if !profile.require_execution_audit {
        anyhow::bail!("execution audit is mandatory");
    }
    if profile.risk_rules.workspace_write == ApprovalMode::Allow
        || profile.risk_rules.process_execute == ApprovalMode::Allow
    {
        anyhow::bail!("workspace write and process execution cannot be auto-allowed");
    }
    for (name, mode) in [
        ("network", profile.risk_rules.network),
        ("install", profile.risk_rules.install),
        ("destructive", profile.risk_rules.destructive),
        ("host_elevation", profile.risk_rules.host_elevation),
    ] {
        if !matches!(mode, ApprovalMode::ApproveOnce | ApprovalMode::Deny) {
            anyhow::bail!("{name} authority must be approve_once or deny");
        }
    }
    if profile.risk_rules.credential_access != ApprovalMode::Deny {
        anyhow::bail!("credential access must be denied");
    }
    Ok(())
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
    #[serde(default)]
    pub maintenance: SchedulerWorkerProfileConfig,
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

    pub fn programs_config_path(&self) -> PathBuf {
        self.profile_dir.join(PROGRAMS_CONFIG_FILE_NAME)
    }
}

pub fn validate_programs_profile_edition(team_enforced: bool) -> Result<()> {
    if team_enforced {
        anyhow::bail!("program.team_edition_denied");
    }
    Ok(())
}

pub fn initialize_workspace_local_profile(root: impl AsRef<Path>) -> Result<LocalProfileLayout> {
    initialize_workspace_local_profile_inner(root, None, None)
}

/// Initializes a `zen-personal` workspace-local `.zen-agent/` profile with
/// Docker-free native local sandbox + supervised approval enabled by default.
pub fn initialize_personal_local_profile(root: impl AsRef<Path>) -> Result<LocalProfileLayout> {
    initialize_workspace_local_profile_inner(
        root,
        Some(SandboxProfileConfig::default_personal_native()),
        Some(ApprovalProfileConfig::default_personal_supervised()),
    )
}

fn initialize_workspace_local_profile_inner(
    root: impl AsRef<Path>,
    sandbox: Option<SandboxProfileConfig>,
    approval: Option<ApprovalProfileConfig>,
) -> Result<LocalProfileLayout> {
    let layout = LocalProfileLayout::workspace_local(root);
    fs::create_dir_all(&layout.profile_dir)?;
    fs::create_dir_all(layout.skills_dir())?;

    write_json_if_missing(
        &layout.service_config_path,
        &ServiceProfileConfig {
            feishu: None,
            auth: Some(AuthProfileConfig::local_dev()),
            mobile_http: None,
            local_workbench: None,
            web_retrieval: None,
            subagents: None,
            bind_address: DEFAULT_BIND_ADDRESS.to_owned(),
            database_url: None,
            workspace_root: None,
            background_scheduler: None,
            scheduler: Some(SchedulerProfileConfig {
                maintenance: SchedulerWorkerProfileConfig {
                    enabled: Some(true),
                    interval_ms: Some(1_000),
                    batch_limit: Some(10),
                    max_concurrency: Some(1),
                    lease_ttl_ms: Some(30_000),
                    execution_timeout_ms: Some(300_000),
                },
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
            semantic_memory: None,
            history_evidence: None,
            knowledge_feedback: None,
            max_model_tool_turns: None,
            session_tool_budget: None,
            plan_mode_default: false,
            llm_compaction: None,
            llm_compaction_breaker: None,
            semantic_fold: None,
            calibration_rollout: None,
            sandbox,
            approval,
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
    let config: Option<ServiceProfileConfig> = load_optional_json(path)?;
    if let Some(config) = &config {
        config.validate_security()?;
    }
    Ok(config)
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

#[cfg(test)]
mod auth_origin_tests {
    use super::*;

    #[test]
    fn auth_public_origin_accepts_https_and_loopback_http_and_rejects_invalid() {
        let mut auth = AuthProfileConfig::local_dev();
        auth.public_origin = Some("https://zen.internal.example.com:8443".into());
        assert_eq!(
            auth.validated_public_origin().unwrap().as_deref(),
            Some("https://zen.internal.example.com:8443")
        );

        auth.public_origin = Some("http://127.0.0.1:8089".into());
        assert_eq!(
            auth.validated_public_origin().unwrap().as_deref(),
            Some("http://127.0.0.1:8089")
        );

        for bad in [
            "http://zen.internal.example.com",
            "https://zen.internal.example.com/team/",
            "https://zen.internal.example.com/",
            "https://zen.internal.example.com?a=1",
            "https://zen.internal.example.com#frag",
            "https://user:pass@zen.internal.example.com",
            "not-a-url",
        ] {
            auth.public_origin = Some(bad.into());
            assert!(
                auth.validated_public_origin().is_err(),
                "expected {bad} to be rejected"
            );
        }
    }

    #[test]
    fn programs_profile_helpers_and_team_edition_guard() {
        assert_eq!(PROGRAMS_CONFIG_FILE_NAME, "programs.toml");
        let layout = LocalProfileLayout::from_profile_dir("C:/tmp/.zen-agent");
        assert!(layout.programs_config_path().ends_with("programs.toml"));
        assert!(validate_programs_profile_edition(false).is_ok());
        let err = validate_programs_profile_edition(true).unwrap_err();
        assert!(
            err.to_string().contains("program.team_edition_denied"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn service_profile_parses_local_workbench_and_rejects_unknown_fields() {
        let decoded: ServiceProfileConfig = serde_json::from_str(
            r#"{
  "bind_address":"127.0.0.1:50051",
  "chat_model":{"provider":"stub"},
  "local_workbench":{
    "enabled":true,
    "listen_address":"127.0.0.1:0",
    "allowed_origins":["http://127.0.0.1:5173","tauri://localhost"]
  }
}"#,
        )
        .expect("service profile with local_workbench");
        let workbench = decoded.local_workbench.expect("local_workbench parsed");
        assert!(workbench.enabled);
        assert_eq!(workbench.listen_address, "127.0.0.1:0");
        assert_eq!(
            workbench.allowed_origins,
            vec![
                "http://127.0.0.1:5173".to_owned(),
                "tauri://localhost".to_owned()
            ]
        );
        assert_eq!(workbench.max_sse_connections, 8);

        let unknown: Result<LocalWorkbenchProfileConfig, _> = serde_json::from_str(
            r#"{
  "enabled":true,
  "listen_address":"127.0.0.1:0",
  "allowed_origins":["http://127.0.0.1:5173"],
  "allow_cookie_session":true
}"#,
        );
        assert!(
            unknown.is_err(),
            "unknown legacy cookie field must be rejected"
        );

        for bad_origin in [
            "http://local\thost:5173",
            "http://localhost\r\n:5173",
            "http://localhost:0",
            "tauri://LOCALHOST",
            "tauri://localhost:",
            "app://bad host",
        ] {
            let err = validate_local_workbench_origin(bad_origin).unwrap_err();
            assert!(
                err.to_string().contains("workbench.invalid_allowed_origin"),
                "origin {bad_origin:?}: {err}"
            );
        }

        let bad_profile: ServiceProfileConfig = serde_json::from_str(
            r#"{
  "bind_address":"127.0.0.1:50051",
  "chat_model":{"provider":"stub"},
  "local_workbench":{
    "enabled":true,
    "listen_address":"0.0.0.0:43123",
    "allowed_origins":["http://127.0.0.1:5173"]
  }
}"#,
        )
        .expect("parse profile");
        assert!(
            bad_profile
                .validate_security()
                .unwrap_err()
                .to_string()
                .contains("workbench.non_loopback_listen_forbidden")
        );
    }

    #[test]
    fn local_workbench_static_dir_validation_matrix() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let profile_dir = root.join(".zen-agent");
        std::fs::create_dir_all(&profile_dir)?;

        let web_dir = root.join("workbench-web");
        std::fs::create_dir_all(&web_dir)?;
        std::fs::write(web_dir.join("index.html"), "<!doctype html><html></html>")?;

        // 1. static_dir omitted + empty allowed_origins -> workbench.invalid_allowed_origin
        let no_static_no_origins = LocalWorkbenchProfileConfig {
            enabled: true,
            listen_address: "127.0.0.1:0".to_owned(),
            allowed_origins: vec![],
            static_dir: None,
            max_sse_connections: 8,
        };
        let err = validate_local_workbench_profile(
            &no_static_no_origins,
            None,
            None,
            Some(&profile_dir),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("workbench.invalid_allowed_origin"),
            "unexpected error: {err}"
        );

        // 2. Valid static_dir + empty allowed_origins -> succeeds, returns canonical PathBuf
        let valid_relative = LocalWorkbenchProfileConfig {
            enabled: true,
            listen_address: "127.0.0.1:0".to_owned(),
            allowed_origins: vec![],
            static_dir: Some("./workbench-web".to_owned()),
            max_sse_connections: 8,
        };
        let (addr, origins, resolved_static) = validate_local_workbench_profile(
            &valid_relative,
            None,
            None,
            Some(&profile_dir),
        )?;
        assert_eq!(addr, "127.0.0.1:0".parse::<std::net::SocketAddr>()?);
        assert!(origins.is_empty());
        assert_eq!(resolved_static, Some(std::fs::canonicalize(&web_dir)?));

        // 3. Invalid static_dir cases -> workbench.invalid_static_dir
        let missing_index_dir = root.join("no-index");
        std::fs::create_dir_all(&missing_index_dir)?;

        let inside_zen_agent = profile_dir.join("web");
        std::fs::create_dir_all(&inside_zen_agent)?;
        std::fs::write(inside_zen_agent.join("index.html"), "<html></html>")?;

        let inside_git = root.join(".GIT").join("web");
        std::fs::create_dir_all(&inside_git)?;
        std::fs::write(inside_git.join("index.html"), "<html></html>")?;

        let inside_ssh = root.join(".ssh").join("web");
        std::fs::create_dir_all(&inside_ssh)?;
        std::fs::write(inside_ssh.join("index.html"), "<html></html>")?;

        let inside_env = root.join(".env").join("web");
        std::fs::create_dir_all(&inside_env)?;
        std::fs::write(inside_env.join("index.html"), "<html></html>")?;

        for bad_static in [
            "".to_owned(),
            "   ".to_owned(),
            "../workbench-web".to_owned(),
            "sub\\workbench-web".to_owned(),
            format!("a/{}", "x".repeat(520)),
            "web\0dir".to_owned(),
            "./does-not-exist".to_owned(),
            "./no-index".to_owned(),
            "./.zen-agent/web".to_owned(),
            "./.GIT/web".to_owned(),
            "./.ssh/web".to_owned(),
            "./.env/web".to_owned(),
            r"\\server\share\web".to_owned(),
            "//server/share/web".to_owned(),
            inside_zen_agent.to_string_lossy().into_owned(),
        ] {
            let cfg = LocalWorkbenchProfileConfig {
                enabled: true,
                listen_address: "127.0.0.1:0".to_owned(),
                allowed_origins: vec![],
                static_dir: Some(bad_static.clone()),
                max_sse_connections: 8,
            };
            let err =
                validate_local_workbench_profile(&cfg, None, None, Some(&profile_dir)).unwrap_err();
            assert!(
                err.to_string().contains("workbench.invalid_static_dir"),
                "expected invalid_static_dir for {bad_static:?}, got: {err}"
            );
        }

        // 4. team_enforced == true with static_dir -> workbench.team_edition_denied
        let team_profile: ServiceProfileConfig = serde_json::from_str(
            r#"{
  "bind_address":"127.0.0.1:50051",
  "auth":{"mode":"team_enforced","listen_address":"127.0.0.1:8080"},
  "chat_model":{"provider":"stub"},
  "local_workbench":{
    "enabled":true,
    "listen_address":"127.0.0.1:0",
    "allowed_origins":[],
    "static_dir":"./workbench-web"
  }
}"#,
        )?;
        let err = team_profile.validate_security().unwrap_err();
        assert!(
            err.to_string().contains("workbench.team_edition_denied"),
            "unexpected team error: {err}"
        );
        Ok(())
    }
}
