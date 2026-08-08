mod event;
mod event_loop;
mod sequence;

pub use event::*;
pub use event_loop::*;
pub use sequence::*;

use tokio::sync::{mpsc, watch};

use crate::app::TerminalAction;
use crate::effect::EffectCompletion;

#[derive(Debug, Clone)]
pub struct RuntimeIngress {
    terminal_tx: mpsc::Sender<TerminalAction>,
    service_tx: mpsc::Sender<ScopedServiceBatch>,
    timer_tx: watch::Sender<Option<TimerEvent>>,
}

#[derive(Debug)]
pub struct RuntimeQueues {
    pub terminal_rx: mpsc::Receiver<TerminalAction>,
    pub service_rx: mpsc::Receiver<ScopedServiceBatch>,
    pub completion_rx: mpsc::Receiver<EffectCompletion>,
    pub timer_rx: watch::Receiver<Option<TimerEvent>>,
}

impl RuntimeIngress {
    pub fn new(completion_rx: mpsc::Receiver<EffectCompletion>) -> (Self, RuntimeQueues) {
        let (terminal_tx, terminal_rx) = mpsc::channel(TERMINAL_QUEUE_CAPACITY);
        let (service_tx, service_rx) = mpsc::channel(SERVICE_QUEUE_CAPACITY);
        let (timer_tx, timer_rx) = watch::channel(None);

        (
            Self {
                terminal_tx,
                service_tx,
                timer_tx,
            },
            RuntimeQueues {
                terminal_rx,
                service_rx,
                completion_rx,
                timer_rx,
            },
        )
    }

    pub async fn send_terminal(
        &self,
        action: TerminalAction,
    ) -> Result<(), mpsc::error::SendError<TerminalAction>> {
        self.terminal_tx.send(action).await
    }

    pub fn try_send_terminal(
        &self,
        action: TerminalAction,
    ) -> Result<(), mpsc::error::TrySendError<TerminalAction>> {
        self.terminal_tx.try_send(action)
    }

    pub async fn send_service(
        &self,
        batch: ScopedServiceBatch,
    ) -> Result<(), mpsc::error::SendError<ScopedServiceBatch>> {
        self.service_tx.send(batch).await
    }

    pub fn try_send_service(
        &self,
        batch: ScopedServiceBatch,
    ) -> Result<(), mpsc::error::TrySendError<ScopedServiceBatch>> {
        self.service_tx.try_send(batch)
    }

    pub fn publish_timer(&self, event: TimerEvent) -> Option<TimerEvent> {
        self.timer_tx.send_replace(Some(event))
    }
}
