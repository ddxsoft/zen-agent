use anyhow::{anyhow, bail, Result};
use clap::Parser;
use std::time::Duration;
use zen_agent_client::config::DEFAULT_SERVICE_ENDPOINT;

pub const MAX_PROMPT_TIMEOUT_MS: u64 = 1_800_000;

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
#[command(
    name = "zen-agent-acp",
    version,
    about = "Zen Agent ACP stdio bridge"
)]
pub struct CliArgs {
    #[arg(long)]
    pub endpoint: Option<String>,
    #[arg(long, default_value_t = 600_000)]
    pub prompt_timeout_ms: u64,
    #[arg(long, default_value_t = 5_000)]
    pub writer_enqueue_timeout_ms: u64,
    #[arg(long, default_value_t = 5_000)]
    pub shutdown_grace_ms: u64,
    #[arg(long, default_value_t = 64)]
    pub max_sessions: usize,
    #[arg(long, default_value_t = 8)]
    pub max_in_flight_turns: usize,
}

impl TryFrom<CliArgs> for AcpBridgeConfig {
    type Error = anyhow::Error;

    fn try_from(args: CliArgs) -> Result<Self> {
        let endpoint = args
            .endpoint
            .unwrap_or_else(|| DEFAULT_SERVICE_ENDPOINT.to_owned());
        zen_agent_client::error::validate_endpoint(&endpoint)
            .map_err(|_| anyhow!("--endpoint must be a valid http(s) endpoint"))?;
        let prompt_timeout = positive_duration("--prompt-timeout-ms", args.prompt_timeout_ms)?;
        if args.prompt_timeout_ms > MAX_PROMPT_TIMEOUT_MS {
            bail!("--prompt-timeout-ms must be at most {MAX_PROMPT_TIMEOUT_MS}");
        }
        Ok(Self {
            endpoint,
            prompt_timeout,
            writer_enqueue_timeout: positive_duration(
                "--writer-enqueue-timeout-ms",
                args.writer_enqueue_timeout_ms,
            )?,
            shutdown_grace: positive_duration(
                "--shutdown-grace-ms",
                args.shutdown_grace_ms,
            )?,
            max_sessions: positive_count("--max-sessions", args.max_sessions)?,
            max_in_flight_turns: positive_count(
                "--max-in-flight-turns",
                args.max_in_flight_turns,
            )?,
        })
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
