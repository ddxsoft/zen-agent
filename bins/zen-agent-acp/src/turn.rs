use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InFlightTurn {
    pub request_id: String,
    pub turn_id: String,
    pub turn_start_cursor: u64,
    pub state: TurnState,
    pub last_sequence: Option<u64>,
    pub terminal_deadline: Instant,
}

impl InFlightTurn {
    pub fn new(
        request_id: String,
        turn_id: String,
        turn_start_cursor: u64,
        prompt_timeout: Duration,
    ) -> Self {
        Self {
            request_id,
            turn_id,
            turn_start_cursor,
            state: TurnState::Submitting,
            last_sequence: None,
            terminal_deadline: Instant::now() + prompt_timeout,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnState {
    Submitting,
    Streaming,
    DenyingApproval,
    CancellingUnsupported,
    Completed,
    Refused,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnRuntimeConfig {
    pub prompt_timeout: Duration,
    pub approval_rpc_timeout: Duration,
    pub approval_confirm_timeout: Duration,
    pub prebuffer_max_events: usize,
    pub prebuffer_max_bytes: usize,
}

impl TurnRuntimeConfig {
    pub const fn new(prompt_timeout: Duration) -> Self {
        Self {
            prompt_timeout,
            approval_rpc_timeout: Duration::from_secs(2),
            approval_confirm_timeout: Duration::from_secs(10),
            prebuffer_max_events: 128,
            prebuffer_max_bytes: 1024 * 1024,
        }
    }

    pub const fn from_bridge(config: &crate::config::AcpBridgeConfig) -> Self {
        Self::new(config.prompt_timeout)
    }
}
