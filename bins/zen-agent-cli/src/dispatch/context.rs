use tokio_util::sync::CancellationToken;
use zen_agent_client::{ClientError, ZenAgentClient};

pub use crate::output::{ColorMode, OutputMode};

#[derive(Debug)]
pub struct CommandContext {
    pub client: ZenAgentClient,
    pub output: OutputMode,
    pub color: ColorMode,
    pub cancellation: CancellationToken,
    pub event_sender: Option<tokio::sync::mpsc::Sender<super::CommandEvent>>,
    pub profile_dir: Option<std::path::PathBuf>,
}

impl CommandContext {
    pub fn from_endpoint(endpoint: impl Into<String>) -> Result<Self, ClientError> {
        Self::from_endpoint_with_modes(endpoint, OutputMode::Human, ColorMode::Auto)
    }

    pub fn from_endpoint_with_modes(
        endpoint: impl Into<String>,
        output: OutputMode,
        color: ColorMode,
    ) -> Result<Self, ClientError> {
        Ok(Self {
            client: ZenAgentClient::connect_lazy(endpoint)?,
            output,
            color,
            cancellation: CancellationToken::new(),
            event_sender: None,
            profile_dir: None,
        })
    }
}
