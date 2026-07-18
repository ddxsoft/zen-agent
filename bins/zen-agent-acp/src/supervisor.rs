use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

use tokio::sync::{broadcast, OwnedSemaphorePermit, Semaphore};

use crate::{
    error::{BridgeError, BridgeErrorKind},
    transport::TransportSignal,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ConnectionPhase {
    Accepting = 0,
    Closing = 1,
    Closed = 2,
    Failed = 3,
}

#[derive(Debug)]
struct SupervisorInner {
    admission: Arc<Semaphore>,
    phase: AtomicU8,
    signals: broadcast::Sender<TransportSignal>,
}

#[derive(Clone, Debug)]
pub struct ConnectionSupervisor(Arc<SupervisorInner>);

impl ConnectionSupervisor {
    pub fn new(max_in_flight_turns: usize) -> Self {
        let (signals, _) = broadcast::channel(8);
        Self(Arc::new(SupervisorInner {
            admission: Arc::new(Semaphore::new(max_in_flight_turns)),
            phase: AtomicU8::new(ConnectionPhase::Accepting as u8),
            signals,
        }))
    }

    pub fn phase(&self) -> ConnectionPhase {
        match self.0.phase.load(Ordering::Acquire) {
            0 => ConnectionPhase::Accepting,
            1 => ConnectionPhase::Closing,
            2 => ConnectionPhase::Closed,
            _ => ConnectionPhase::Failed,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TransportSignal> {
        self.0.signals.subscribe()
    }

    pub fn try_admit_prompt(&self) -> Result<OwnedSemaphorePermit, BridgeError> {
        if self.phase() != ConnectionPhase::Accepting {
            return Err(BridgeError::new(
                BridgeErrorKind::TransportClosed,
                "acp.connection.closing",
            ));
        }
        self.0.admission.clone().try_acquire_owned().map_err(|_| {
            BridgeError::new(
                BridgeErrorKind::ConnectionBusy,
                "acp.connection.turn_capacity",
            )
        })
    }

    pub fn begin_closing(&self) -> bool {
        self.0
            .phase
            .compare_exchange(
                ConnectionPhase::Accepting as u8,
                ConnectionPhase::Closing as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    pub fn fail_task(&self) -> bool {
        if !self.begin_closing() {
            return false;
        }
        let _ = self.0.signals.send(TransportSignal::TaskFailed);
        true
    }
}
