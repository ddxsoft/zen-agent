use anyhow::{anyhow, bail, Result};
use clap::Parser;
use std::time::Duration;
use zen_agent_client::config::resolve_service_endpoint;

pub const DEFAULT_PROMPT_TIMEOUT_MS: u64 = 600_000;
pub const DEFAULT_WRITER_ENQUEUE_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_SHUTDOWN_GRACE_MS: u64 = 5_000;
pub const MAX_PROMPT_TIMEOUT_MS: u64 = 1_800_000;
pub const DEFAULT_OUTBOUND_QUEUE_CAPACITY: usize = 256;
pub const MAX_JSON_MESSAGE_BYTES: usize = 1024 * 1024;
pub const MAX_SESSIONS: usize = 64;
pub const MAX_IN_FLIGHT_TURNS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportLimits {
    pub max_json_message_bytes: usize,
    pub outbound_queue_capacity: usize,
    pub writer_enqueue_timeout: Duration,
    pub shutdown_grace: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpBridgeConfig {
    pub endpoint: String,
    pub prompt_timeout: Duration,
    pub writer_enqueue_timeout: Duration,
    pub shutdown_grace: Duration,
    pub max_sessions: usize,
    pub max_in_flight_turns: usize,
}

#[derive(Debug, Clone, Parser)]
#[command(name = "zen-agent-acp", version, about = "Zen Agent ACP stdio bridge")]
pub struct CliArgs {
    #[arg(long)]
    pub endpoint: Option<String>,
    #[arg(long)]
    pub profile_dir: Option<std::path::PathBuf>,
    #[arg(long, default_value_t = DEFAULT_PROMPT_TIMEOUT_MS)]
    pub prompt_timeout_ms: u64,
    #[arg(long, default_value_t = DEFAULT_WRITER_ENQUEUE_TIMEOUT_MS)]
    pub writer_enqueue_timeout_ms: u64,
    #[arg(long, default_value_t = DEFAULT_SHUTDOWN_GRACE_MS)]
    pub shutdown_grace_ms: u64,
    #[arg(long, default_value_t = MAX_SESSIONS)]
    pub max_sessions: usize,
    #[arg(long, default_value_t = MAX_IN_FLIGHT_TURNS)]
    pub max_in_flight_turns: usize,
}

impl TryFrom<CliArgs> for AcpBridgeConfig {
    type Error = anyhow::Error;

    fn try_from(args: CliArgs) -> Result<Self> {
        let endpoint = resolve_service_endpoint(args.endpoint, args.profile_dir)?;
        zen_agent_client::error::validate_endpoint(&endpoint)
            .map_err(|_| anyhow!("--endpoint must be a valid http(s) endpoint"))?;
        let prompt_timeout = positive_duration("--prompt-timeout-ms", args.prompt_timeout_ms)?;
        if args.prompt_timeout_ms > MAX_PROMPT_TIMEOUT_MS {
            bail!("--prompt-timeout-ms must be at most {MAX_PROMPT_TIMEOUT_MS}");
        }
        let config = Self {
            endpoint,
            prompt_timeout,
            writer_enqueue_timeout: positive_duration(
                "--writer-enqueue-timeout-ms",
                args.writer_enqueue_timeout_ms,
            )?,
            shutdown_grace: positive_duration("--shutdown-grace-ms", args.shutdown_grace_ms)?,
            max_sessions: positive_count("--max-sessions", args.max_sessions)?,
            max_in_flight_turns: positive_count("--max-in-flight-turns", args.max_in_flight_turns)?,
        };
        config.validate()?;
        Ok(config)
    }
}

impl AcpBridgeConfig {
    pub fn validate(&self) -> Result<()> {
        if self.max_sessions == 0 || self.max_sessions > MAX_SESSIONS {
            bail!("--max-sessions must be between 1 and {MAX_SESSIONS}");
        }
        if self.max_in_flight_turns == 0 || self.max_in_flight_turns > MAX_IN_FLIGHT_TURNS {
            bail!("--max-in-flight-turns must be between 1 and {MAX_IN_FLIGHT_TURNS}");
        }
        if self.writer_enqueue_timeout.is_zero() || self.shutdown_grace.is_zero() {
            bail!("transport timeouts must be greater than zero");
        }
        Ok(())
    }

    pub fn transport_limits(&self) -> TransportLimits {
        TransportLimits {
            max_json_message_bytes: MAX_JSON_MESSAGE_BYTES,
            outbound_queue_capacity: DEFAULT_OUTBOUND_QUEUE_CAPACITY,
            writer_enqueue_timeout: self.writer_enqueue_timeout,
            shutdown_grace: self.shutdown_grace,
        }
    }
}

fn positive_duration(flag: &'static str, value: u64) -> Result<Duration> {
    if value == 0 {
        bail!("{flag} must be greater than zero");
    }
    Ok(Duration::from_millis(value))
}

fn positive_count(flag: &'static str, value: usize) -> Result<usize> {
    if value == 0 {
        bail!("{flag} must be greater than zero");
    }
    Ok(value)
}
