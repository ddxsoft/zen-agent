use tokio_util::sync::CancellationToken;
use zen_agent_client::{ClientError, ZenAgentClient};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Human,
    Plain,
    Json,
    Jsonl,
    Quiet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

#[derive(Debug)]
pub struct CommandContext {
    pub client: ZenAgentClient,
    pub output: OutputMode,
    pub color: ColorMode,
    pub cancellation: CancellationToken,
}

impl CommandContext {
    pub fn from_endpoint(endpoint: impl Into<String>) -> Result<Self, ClientError> {
        Ok(Self {
            client: ZenAgentClient::connect_lazy(endpoint)?,
            output: OutputMode::Human,
            color: ColorMode::Auto,
            cancellation: CancellationToken::new(),
        })
    }
}
