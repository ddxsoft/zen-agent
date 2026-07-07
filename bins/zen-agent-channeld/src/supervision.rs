use crate::config::{ChanneldConfig, SupervisionConfig};
use crate::health::ChanneldHealthSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackoffPolicy {
    initial_backoff_ms: u64,
    max_backoff_ms: u64,
}

impl BackoffPolicy {
    pub fn from_config(config: &SupervisionConfig) -> Self {
        Self {
            initial_backoff_ms: config.initial_backoff_ms,
            max_backoff_ms: config.max_backoff_ms,
        }
    }

    pub fn next_backoff_ms(&self, failure_count: u32) -> u64 {
        let multiplier = 2_u64.saturating_pow(failure_count.min(16));
        self.initial_backoff_ms
            .saturating_mul(multiplier)
            .min(self.max_backoff_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChanneldRuntimeState {
    pub service_connection_state: String,
    pub listener_state: String,
    pub poll_state: String,
    pub last_error_reason_code: Option<String>,
    pub email_checkpoint_cursor_summary: Option<String>,
    pub shutdown_requested: bool,
}

impl Default for ChanneldRuntimeState {
    fn default() -> Self {
        Self {
            service_connection_state: "not_started".to_owned(),
            listener_state: "not_started".to_owned(),
            poll_state: "not_started".to_owned(),
            last_error_reason_code: None,
            email_checkpoint_cursor_summary: None,
            shutdown_requested: false,
        }
    }
}

pub fn snapshot_from_runtime(
    config: &ChanneldConfig,
    state: &ChanneldRuntimeState,
) -> ChanneldHealthSnapshot {
    let mut snapshot = ChanneldHealthSnapshot::from_config(config);
    snapshot.service_connection_state = state.service_connection_state.clone();
    snapshot.listener_state = state.listener_state.clone();
    snapshot.poll_state = state.poll_state.clone();
    snapshot.last_error_reason_code = state.last_error_reason_code.clone();
    snapshot.email_checkpoint_cursor_summary = state.email_checkpoint_cursor_summary.clone();
    snapshot.shutdown_requested = state.shutdown_requested;
    snapshot
}
