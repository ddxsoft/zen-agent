use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChanneldConfig {
    pub service: ServiceBridgeConfig,
    pub feishu_webhook: FeishuWebhookConfig,
    pub email_poll: EmailPollConfig,
    pub health: HealthConfig,
    pub supervision: SupervisionConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceBridgeConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_bridge_secret_ref: Option<String>,
    pub grpc_endpoint: String,
    pub connect_timeout_ms: u64,
    pub request_timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeishuWebhookConfig {
    pub enabled: bool,
    pub listen_addr: String,
    pub adapter_id: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmailPollConfig {
    pub enabled: bool,
    pub adapter_id: String,
    pub interval_ms: u64,
    pub batch_limit: usize,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub checkpoint_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HealthConfig {
    pub enabled: bool,
    pub listen_addr: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SupervisionConfig {
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub health_log_interval_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChanneldConfigSummary {
    pub service_grpc_endpoint: String,
    pub feishu_webhook_enabled: bool,
    pub feishu_webhook_listen_addr: String,
    pub feishu_webhook_adapter_id: String,
    pub feishu_webhook_path: String,
    pub email_poll_enabled: bool,
    pub email_poll_adapter_id: String,
    pub email_poll_interval_ms: u64,
    pub email_poll_batch_limit: usize,
    pub email_poll_checkpoint_path_configured: bool,
    pub health_enabled: bool,
    pub health_listen_addr: String,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub health_log_interval_ms: u64,
}

impl Default for ServiceBridgeConfig {
    fn default() -> Self {
        Self {
            channel_bridge_secret_ref: None,
            grpc_endpoint: "http://127.0.0.1:50051".to_owned(),
            connect_timeout_ms: 3_000,
            request_timeout_ms: 10_000,
        }
    }
}

impl Default for FeishuWebhookConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            listen_addr: "127.0.0.1:8088".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            path: "/webhook/feishu".to_owned(),
        }
    }
}

impl Default for EmailPollConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            adapter_id: "email.default".to_owned(),
            interval_ms: 5_000,
            batch_limit: 20,
            checkpoint_path: None,
        }
    }
}

impl Default for HealthConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            listen_addr: "127.0.0.1:8089".to_owned(),
        }
    }
}

impl Default for SupervisionConfig {
    fn default() -> Self {
        Self {
            initial_backoff_ms: 250,
            max_backoff_ms: 30_000,
            health_log_interval_ms: 30_000,
        }
    }
}

impl ChanneldConfig {
    pub fn validate(&self) -> Result<()> {
        validate_http_endpoint(&self.service.grpc_endpoint)?;
        if let Some(reference) = &self.service.channel_bridge_secret_ref {
            zen_agent_core::validate_env_secret_ref("auth.channel_bridge_secret_ref", reference)?;
        }
        validate_positive(
            "service.connect_timeout_ms",
            self.service.connect_timeout_ms,
        )?;
        validate_positive(
            "service.request_timeout_ms",
            self.service.request_timeout_ms,
        )?;
        validate_adapter_id("feishu_webhook.adapter_id", &self.feishu_webhook.adapter_id)?;
        validate_adapter_id("email_poll.adapter_id", &self.email_poll.adapter_id)?;
        validate_path("feishu_webhook.path", &self.feishu_webhook.path)?;
        validate_socket_addr(
            "feishu_webhook.listen_addr",
            &self.feishu_webhook.listen_addr,
        )?;
        validate_socket_addr("health.listen_addr", &self.health.listen_addr)?;
        validate_health_loopback(&self.health)?;
        validate_positive("email_poll.interval_ms", self.email_poll.interval_ms)?;
        if self.email_poll.batch_limit == 0 {
            return Err(anyhow!("email_poll.batch_limit must be greater than zero"));
        }
        validate_positive(
            "supervision.initial_backoff_ms",
            self.supervision.initial_backoff_ms,
        )?;
        validate_positive(
            "supervision.max_backoff_ms",
            self.supervision.max_backoff_ms,
        )?;
        if self.supervision.initial_backoff_ms > self.supervision.max_backoff_ms {
            return Err(anyhow!(
                "supervision.initial_backoff_ms must be <= supervision.max_backoff_ms"
            ));
        }
        validate_positive(
            "supervision.health_log_interval_ms",
            self.supervision.health_log_interval_ms,
        )?;
        Ok(())
    }

    pub fn redacted_summary(&self) -> ChanneldConfigSummary {
        ChanneldConfigSummary {
            service_grpc_endpoint: self.service.grpc_endpoint.clone(),
            feishu_webhook_enabled: self.feishu_webhook.enabled,
            feishu_webhook_listen_addr: self.feishu_webhook.listen_addr.clone(),
            feishu_webhook_adapter_id: self.feishu_webhook.adapter_id.clone(),
            feishu_webhook_path: self.feishu_webhook.path.clone(),
            email_poll_enabled: self.email_poll.enabled,
            email_poll_adapter_id: self.email_poll.adapter_id.clone(),
            email_poll_interval_ms: self.email_poll.interval_ms,
            email_poll_batch_limit: self.email_poll.batch_limit,
            email_poll_checkpoint_path_configured: self.email_poll.checkpoint_path.is_some(),
            health_enabled: self.health.enabled,
            health_listen_addr: self.health.listen_addr.clone(),
            initial_backoff_ms: self.supervision.initial_backoff_ms,
            max_backoff_ms: self.supervision.max_backoff_ms,
            health_log_interval_ms: self.supervision.health_log_interval_ms,
        }
    }
}

pub fn load_channeld_config(path: Option<&Path>) -> Result<ChanneldConfig> {
    let Some(path) = path else {
        let config = ChanneldConfig::default();
        config.validate()?;
        return Ok(config);
    };
    let payload = fs::read_to_string(path)
        .with_context(|| format!("failed to read channeld config: {}", path.display()))?;
    let config: ChanneldConfig = toml::from_str(&payload)
        .with_context(|| format!("failed to parse channeld config: {}", path.display()))?;
    config.validate()?;
    Ok(config)
}

fn empty_string_as_none<'de, D>(deserializer: D) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }))
}

fn validate_http_endpoint(value: &str) -> Result<()> {
    let valid = value.parse::<http::Uri>().ok().is_some_and(|uri| {
        matches!(uri.scheme_str(), Some("http" | "https"))
            && uri
                .authority()
                .is_some_and(|authority| !authority.as_str().contains('@'))
            && uri.path() == "/"
            && uri.query().is_none()
            && !value.contains('#')
    });
    if valid {
        Ok(())
    } else {
        Err(anyhow!(
            "service.grpc_endpoint must be an http(s) origin without credentials, path, query or fragment"
        ))
    }
}

fn validate_adapter_id(field: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() || value.contains(char::is_whitespace) {
        Err(anyhow!(
            "{field} must be a non-empty adapter id without whitespace"
        ))
    } else {
        Ok(())
    }
}

fn validate_path(field: &str, value: &str) -> Result<()> {
    if value.starts_with('/') && !value.contains(char::is_whitespace) {
        Ok(())
    } else {
        Err(anyhow!(
            "{field} must start with '/' and contain no whitespace"
        ))
    }
}

fn validate_socket_addr(field: &str, value: &str) -> Result<SocketAddr> {
    value
        .parse::<SocketAddr>()
        .with_context(|| format!("{field} must be a valid socket address"))
}

fn validate_health_loopback(config: &HealthConfig) -> Result<()> {
    if !config.enabled {
        return Ok(());
    }
    let addr = validate_socket_addr("health.listen_addr", &config.listen_addr)?;
    match addr.ip() {
        IpAddr::V4(ip) if ip == Ipv4Addr::LOCALHOST => Ok(()),
        IpAddr::V6(ip) if ip.is_loopback() => Ok(()),
        _ => Err(anyhow!(
            "health.listen_addr must be loopback when health is enabled"
        )),
    }
}

fn validate_positive(field: &str, value: u64) -> Result<()> {
    if value == 0 {
        Err(anyhow!("{field} must be greater than zero"))
    } else {
        Ok(())
    }
}

pub fn load_channeld_config_inputs(
    config_path: Option<&Path>,
    profile_dir: Option<&Path>,
) -> Result<ChanneldConfig> {
    anyhow::ensure!(
        config_path.is_none() || profile_dir.is_none(),
        "--config and --profile-dir are mutually exclusive"
    );
    let Some(profile_dir) = profile_dir else {
        return load_channeld_config(config_path);
    };
    let layout = zen_agent_core::LocalProfileLayout::from_profile_dir(profile_dir);
    let profile = zen_agent_core::load_service_profile_config(&layout.service_config_path)?
        .ok_or_else(|| anyhow!("service.json is required for --profile-dir"))?;
    let feishu = profile
        .feishu
        .as_ref()
        .ok_or_else(|| anyhow!("feishu configuration is required"))?;
    let auth = profile
        .auth
        .as_ref()
        .ok_or_else(|| anyhow!("auth.channel_bridge_secret_ref is required"))?;
    let listen: SocketAddr = profile
        .bind_address
        .parse()
        .context("bind_address is invalid")?;
    anyhow::ensure!(
        listen.ip().is_loopback(),
        "profile channeld requires a loopback service bind_address"
    );
    let config = ChanneldConfig {
        service: ServiceBridgeConfig {
            grpc_endpoint: format!("http://{listen}"),
            channel_bridge_secret_ref: Some(auth.channel_bridge_secret_ref.clone()),
            ..ServiceBridgeConfig::default()
        },
        feishu_webhook: FeishuWebhookConfig {
            enabled: true,
            listen_addr: feishu.webhook_listen_addr.clone(),
            path: feishu.webhook_path()?,
            ..FeishuWebhookConfig::default()
        },
        ..ChanneldConfig::default()
    };
    config.validate()?;
    Ok(config)
}
