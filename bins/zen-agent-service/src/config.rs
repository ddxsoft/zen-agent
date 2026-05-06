use anyhow::{anyhow, Context, Result};
use std::env;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use zen_agent_core::{
    load_service_profile_config, BackgroundSchedulerProfileConfig, ChatModelProfileConfig,
    LocalProfileLayout,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedServiceConfig {
    pub bind_address: SocketAddr,
    pub database_url: String,
    pub profile_dir: PathBuf,
    pub workspace_root: PathBuf,
    pub background_scheduler_enabled: bool,
    pub background_scheduler_tick_interval_ms: u64,
    pub chat_model: ResolvedChatModelConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedChatModelConfig {
    Stub,
    OpenAiCompatible {
        base_url: String,
        model: String,
        api_key_env: String,
        timeout_secs: u64,
    },
}

pub fn default_bind_address() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_051)
}

pub fn default_database_url() -> String {
    "sqlite://./.zen-agent/state.sqlite3".to_owned()
}

pub fn default_profile_dir() -> PathBuf {
    PathBuf::from(".zen-agent")
}

pub fn default_background_scheduler_enabled() -> bool {
    true
}

pub fn default_background_scheduler_tick_interval_ms() -> u64 {
    100
}

pub fn resolve_service_config(
    explicit_bind_address: Option<SocketAddr>,
    explicit_database_url: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<ResolvedServiceConfig> {
    let profile_dir = explicit_profile_dir
        .or_else(|| env::var_os("ZEN_AGENT_PROFILE_DIR").map(PathBuf::from))
        .unwrap_or_else(default_profile_dir);
    let layout = LocalProfileLayout::from_profile_dir(&profile_dir);
    let profile = load_service_profile_config(&layout.service_config_path)?;

    let bind_address = if let Some(bind_address) = explicit_bind_address {
        bind_address
    } else if let Some(raw) = env::var_os("ZEN_AGENT_BIND_ADDRESS") {
        raw.to_string_lossy()
            .parse()
            .context("invalid ZEN_AGENT_BIND_ADDRESS")?
    } else if let Some(bind_address) = profile.as_ref().map(|config| config.bind_address.as_str()) {
        bind_address
            .parse()
            .context("invalid bind_address in profile service.json")?
    } else {
        default_bind_address()
    };

    let database_url = explicit_database_url
        .or_else(|| env::var("ZEN_AGENT_DATABASE_URL").ok())
        .or_else(|| {
            profile
                .as_ref()
                .and_then(|config| config.database_url.clone())
        })
        .unwrap_or_else(|| layout.database_url());
    let workspace_root = match env::var_os("ZEN_AGENT_WORKSPACE_ROOT")
        .map(PathBuf::from)
        .or_else(|| {
            profile
                .as_ref()
                .and_then(|config| config.workspace_root.as_deref())
                .map(PathBuf::from)
        })
        .or_else(|| layout.profile_dir.parent().map(|path| path.to_path_buf()))
    {
        Some(path) => path,
        None => std::env::current_dir()?,
    };
    let chat_model = resolve_chat_model_config(profile.as_ref().map(|config| &config.chat_model))?;
    let background_scheduler_enabled = resolve_background_scheduler_enabled(
        profile
            .as_ref()
            .and_then(|config| config.background_scheduler.as_ref()),
    )?;
    let background_scheduler_tick_interval_ms = resolve_background_scheduler_tick_interval_ms(
        profile
            .as_ref()
            .and_then(|config| config.background_scheduler.as_ref()),
    )?;

    Ok(ResolvedServiceConfig {
        bind_address,
        database_url,
        profile_dir,
        workspace_root,
        background_scheduler_enabled,
        background_scheduler_tick_interval_ms,
        chat_model,
    })
}

fn resolve_background_scheduler_enabled(
    profile: Option<&BackgroundSchedulerProfileConfig>,
) -> Result<bool> {
    env::var("ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED")
        .ok()
        .map(|raw| parse_bool("ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED", &raw))
        .transpose()
        .map(|value| {
            value
                .or_else(|| profile.and_then(|config| config.enabled))
                .unwrap_or_else(default_background_scheduler_enabled)
        })
}

fn resolve_background_scheduler_tick_interval_ms(
    profile: Option<&BackgroundSchedulerProfileConfig>,
) -> Result<u64> {
    let value = env::var("ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS")
        .ok()
        .map(|raw| {
            raw.parse::<u64>()
                .context("invalid ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS")
        })
        .transpose()?
        .or_else(|| profile.and_then(|config| config.tick_interval_ms))
        .unwrap_or_else(default_background_scheduler_tick_interval_ms);

    if value == 0 {
        return Err(anyhow!(
            "background scheduler tick_interval_ms must be greater than 0"
        ));
    }

    Ok(value)
}

fn parse_bool(name: &str, raw: &str) -> Result<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(anyhow!("invalid {name}")),
    }
}

fn resolve_chat_model_config(
    profile: Option<&ChatModelProfileConfig>,
) -> Result<ResolvedChatModelConfig> {
    let provider = env::var("ZEN_AGENT_MODEL_PROVIDER")
        .ok()
        .or_else(|| profile.map(|config| config.provider.clone()))
        .unwrap_or_else(|| "stub".to_owned());

    match provider.as_str() {
        "stub" => Ok(ResolvedChatModelConfig::Stub),
        "openai-compatible" => Ok(ResolvedChatModelConfig::OpenAiCompatible {
            base_url: required_chat_model_field(
                "base_url",
                env::var("ZEN_AGENT_MODEL_BASE_URL").ok(),
                profile.and_then(|config| config.base_url.clone()),
            )?,
            model: required_chat_model_field(
                "model",
                env::var("ZEN_AGENT_MODEL_NAME").ok(),
                profile.and_then(|config| config.model.clone()),
            )?,
            api_key_env: required_chat_model_field(
                "api_key_env",
                env::var("ZEN_AGENT_MODEL_API_KEY_ENV").ok(),
                profile.and_then(|config| config.api_key_env.clone()),
            )?,
            timeout_secs: env::var("ZEN_AGENT_MODEL_TIMEOUT_SECS")
                .ok()
                .map(|raw| {
                    raw.parse::<u64>()
                        .context("invalid ZEN_AGENT_MODEL_TIMEOUT_SECS")
                })
                .transpose()?
                .or_else(|| profile.and_then(|config| config.timeout_secs))
                .unwrap_or(30),
        }),
        _ => Err(anyhow!("unsupported chat model provider `{provider}`")),
    }
}

fn required_chat_model_field(
    field_name: &str,
    env_value: Option<String>,
    profile_value: Option<String>,
) -> Result<String> {
    let value = env_value.or(profile_value).unwrap_or_default();
    if value.trim().is_empty() {
        return Err(anyhow!(
            "openai-compatible chat_model requires non-empty {field_name}"
        ));
    }

    Ok(value)
}
