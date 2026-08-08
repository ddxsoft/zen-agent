use std::time::Instant;

use tokio::sync::mpsc;
use zen_agent_presentation::ChatEventInput;

use crate::app::WatchMode;
use crate::effect::{EffectId, EffectScope};

pub const TERMINAL_QUEUE_CAPACITY: usize = 128;
pub const SERVICE_QUEUE_CAPACITY: usize = 1024;
pub const TIMER_QUEUE_CAPACITY: usize = 1;

#[derive(Debug, Clone)]
pub struct ScopedServiceBatch {
    pub effect_id: EffectId,
    pub scope: EffectScope,
    pub session_id: String,
    pub effective_mode: WatchMode,
    pub notice_code: Option<&'static str>,
    pub events: Vec<ChatEventInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerEvent {
    Tick(Instant),
}

impl super::RuntimeIngress {
    pub fn service_sender(&self) -> mpsc::Sender<ScopedServiceBatch> {
        self.service_tx.clone()
    }
}
