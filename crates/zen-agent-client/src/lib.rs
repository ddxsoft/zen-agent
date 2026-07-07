pub mod config;
pub mod error;
pub mod probe;

use std::time::Duration;

pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_millis(200);

pub fn crate_name() -> &'static str {
    "zen-agent-client"
}

/// Shared tonic connection handle. RPC mapping lands in M2/M3.
pub struct ZenAgentClient {
    endpoint: String,
    channel: tonic::transport::Channel,
}

impl ZenAgentClient {
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn channel(&self) -> tonic::transport::Channel {
        self.channel.clone()
    }
}
