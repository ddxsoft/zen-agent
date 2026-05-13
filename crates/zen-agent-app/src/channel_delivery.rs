#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryAttemptSnapshot {
    pub delivery_attempt_id: String,
    pub egress_event_id: String,
    pub state: String,
    pub details: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedChannelDeliverySnapshot {
    pub egress_event_id: String,
    pub delivery_attempt_id: String,
    pub delivery_state: String,
}
