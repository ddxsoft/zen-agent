pub mod approval;
pub mod auth;
pub mod autonomy;
pub mod call;
pub mod channel;
pub mod chat_session;
pub mod compatibility;
pub mod config;
pub mod connect;
pub mod diagnostics;
pub mod error;
mod event_details;
pub mod events;
pub mod extension;
pub mod health;
pub mod ingress;
pub mod knowledge;
pub mod mapping;
pub mod mcp;
pub mod memory;
pub mod ops_metrics;
pub mod probe;
pub mod profile;
pub mod program;
pub mod provider;
pub mod scheduler;
pub mod session;
pub mod skill;
pub mod skill_client;
pub mod skill_effectiveness;
pub mod skill_usage;
pub mod snapshots;
pub mod stewardship;
pub mod task;
pub mod tui;
pub mod util;
pub mod workspace;

pub use approval::*;
pub use auth::{
    InMemoryProtectedSecretBackend, KeyringProtectedSecretBackend, ProtectedSecretBackend,
};
pub use autonomy::*;
pub use call::*;
pub use channel::*;
pub use chat_session::WebResearchCommand;
pub use chat_session::{
    format_skill_status, parse_skill_directive, ActiveSkillSet, ChatEventLoopBatch,
    ChatEventLoopConfig, ChatEventLoopNotice, ChatEventMode, ChatEventWatcher, ChatSessionDriver,
    ChatSubmitPromptCommand, SkillDirective, SkillDirectiveAction, SkillDirectiveOutcome,
    SkillDirectiveParseResult,
};
pub use compatibility::*;
pub use config::{
    default_profile_dir, load_client_profile_config, resolve_service_endpoint, service_endpoint,
    service_endpoint_with_profile, validate_local_workbench_profile,
    validate_local_workbench_static_dir, ClientProfileConfig, LocalProfileLayout,
    DEFAULT_SERVICE_ENDPOINT,
};
pub use connect::{connect_channel, connect_channel_lazy, map_status};
pub use diagnostics::*;
pub use error::{format_client_error, redact_sensitive, validate_endpoint, ClientError};
pub use events::*;
pub use extension::*;
pub use health::*;
pub use ingress::*;
pub use knowledge::*;
pub use mcp::*;
pub use memory::*;
pub use ops_metrics::*;
pub use probe::probe_service;
pub use profile::*;
pub use program::*;
pub use provider::*;
pub use scheduler::*;
pub use session::*;
pub use skill::*;
pub use skill_client::SkillClient;
pub use skill_effectiveness::*;
pub use skill_usage::*;
pub use snapshots::*;
pub use stewardship::*;
pub use task::*;
pub use util::{non_empty, non_zero, non_zero_i64};
pub use zen_agent_domain::{OpsMetricsFilter, OpsMetricsReport};

use std::time::Duration;

pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_millis(200);

pub fn crate_name() -> &'static str {
    "zen-agent-client"
}

/// Shared tonic connection handle. RPC mapping lands in M2/M3.
#[derive(Debug)]
pub struct ZenAgentClient {
    endpoint: String,
    channel: auth::AuthenticatedChannel,
}

impl ZenAgentClient {
    pub async fn connect(endpoint: impl Into<String>) -> Result<Self, ClientError> {
        let endpoint = endpoint.into();
        let channel = connect_channel(&endpoint).await?;
        Ok(Self { endpoint, channel })
    }

    pub fn connect_lazy(endpoint: impl Into<String>) -> Result<Self, ClientError> {
        let endpoint = endpoint.into();
        let channel = connect_channel_lazy(&endpoint)?;
        Ok(Self { endpoint, channel })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn channel(&self) -> auth::AuthenticatedChannel {
        self.channel.clone()
    }

    pub fn skills(&self) -> SkillClient {
        SkillClient::from_channel(self.channel.clone())
    }
}
