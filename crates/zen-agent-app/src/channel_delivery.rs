#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryAttemptSnapshot {
    pub delivery_attempt_id: String,
    pub egress_event_id: String,
    pub state: String,
    pub details: String,
    pub retry_count: u32,
    pub max_attempts: u32,
    pub next_attempt_at: String,
    pub last_error: String,
    pub terminal_reason: String,
    pub adapter_payload_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedChannelDeliverySnapshot {
    pub egress_event_id: String,
    pub delivery_attempt_id: String,
    pub delivery_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryTickResult {
    pub processed_attempts: usize,
    pub sent: usize,
    pub retry_scheduled: usize,
    pub degraded: usize,
    pub failed: usize,
}
