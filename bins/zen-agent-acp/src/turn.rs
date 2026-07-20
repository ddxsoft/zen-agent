use std::{
    collections::{vec_deque, VecDeque},
    time::{Duration, Instant},
};

use zen_agent_client::RuntimeEventSnapshot;

use crate::error::{BridgeError, BridgeErrorKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InFlightTurn {
    pub request_id: String,
    pub turn_id: String,
    pub turn_start_cursor: u64,
    pub state: TurnState,
    pub cancel_request_id: Option<String>,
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
            cancel_request_id: None,
            last_sequence: None,
            terminal_deadline: Instant::now() + prompt_timeout,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnState {
    Submitting,
    Streaming,
    AwaitingPermission,
    SubmittingPermissionDecision,
    DenyingApproval,
    CancelRequested,
    Cancelling,
    CancellingUnsupported,
    Completed,
    Refused,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnRuntimeConfig {
    pub prompt_timeout: Duration,
    pub cancel_rpc_timeout: Duration,
    pub approval_rpc_timeout: Duration,
    pub approval_confirm_timeout: Duration,
    pub permission_response_timeout: Duration,
    pub prebuffer_max_events: usize,
    pub prebuffer_max_bytes: usize,
}

impl TurnRuntimeConfig {
    pub const fn new(prompt_timeout: Duration) -> Self {
        Self {
            prompt_timeout,
            cancel_rpc_timeout: Duration::from_secs(2),
            approval_rpc_timeout: Duration::from_secs(2),
            approval_confirm_timeout: Duration::from_secs(10),
            permission_response_timeout: Duration::from_secs(5 * 60),
            prebuffer_max_events: 128,
            prebuffer_max_bytes: 1024 * 1024,
        }
    }

    pub const fn from_bridge(config: &crate::config::AcpBridgeConfig) -> Self {
        Self::new(config.prompt_timeout)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SequenceDecision {
    Accept,
    Duplicate,
    LegacyAccept,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SequenceTracker {
    last_sequence: u64,
}

impl SequenceTracker {
    pub const fn new(turn_start_cursor: u64) -> Self {
        Self {
            last_sequence: turn_start_cursor,
        }
    }

    pub fn observe(&mut self, sequence: u64) -> Result<SequenceDecision, BridgeError> {
        if sequence == 0 {
            return Ok(SequenceDecision::LegacyAccept);
        }
        if sequence <= self.last_sequence {
            return Ok(SequenceDecision::Duplicate);
        }
        let expected = self.last_sequence.checked_add(1).ok_or_else(|| {
            BridgeError::new(BridgeErrorKind::Internal, "acp.event.sequence_overflow")
        })?;
        if sequence != expected {
            return Err(BridgeError::new(
                BridgeErrorKind::Internal,
                "acp.event.sequence_gap",
            ));
        }
        self.last_sequence = sequence;
        Ok(SequenceDecision::Accept)
    }

    pub const fn last_sequence(&self) -> u64 {
        self.last_sequence
    }
}

#[derive(Debug)]
pub struct PreCorrelationBuffer {
    events: VecDeque<RuntimeEventSnapshot>,
    bytes: usize,
    max_events: usize,
    max_bytes: usize,
}

impl PreCorrelationBuffer {
    pub fn new(max_events: usize, max_bytes: usize) -> Self {
        Self {
            events: VecDeque::new(),
            bytes: 0,
            max_events,
            max_bytes,
        }
    }

    pub fn event_size(event: &RuntimeEventSnapshot) -> usize {
        event
            .payload_json
            .len()
            .saturating_add(event.event_type.len())
            .saturating_add(event.session_id.len())
            .saturating_add(32)
    }

    pub fn push(&mut self, event: RuntimeEventSnapshot) -> Result<(), BridgeError> {
        let event_size = Self::event_size(&event);
        let next_bytes = self.bytes.checked_add(event_size).ok_or_else(|| {
            BridgeError::new(BridgeErrorKind::Internal, "acp.event.prebuffer_overflow")
        })?;
        if self.events.len() >= self.max_events || next_bytes > self.max_bytes {
            return Err(BridgeError::new(
                BridgeErrorKind::Internal,
                "acp.event.prebuffer_overflow",
            ));
        }
        self.bytes = next_bytes;
        self.events.push_back(event);
        Ok(())
    }

    pub fn drain(&mut self) -> vec_deque::Drain<'_, RuntimeEventSnapshot> {
        self.bytes = 0;
        self.events.drain(..)
    }
}
