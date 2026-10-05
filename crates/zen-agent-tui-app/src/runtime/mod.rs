mod event;
mod event_loop;
mod sequence;

pub use event::*;
pub use event_loop::*;
pub use sequence::*;

pub async fn run_supervised_runtime<D, R>(
    mut driver: RuntimeDriver<D, R>,
    mut terminal_task: tokio::task::JoinHandle<std::io::Result<()>>,
    timer_task: tokio::task::JoinHandle<()>,
    stopped: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> anyhow::Result<RuntimeStats>
where
    D: EffectDispatcher,
    R: RuntimeRenderer,
    R::Error: std::error::Error + Send + Sync + 'static,
{
    let mut terminal_joined = false;
    let result = tokio::select! {
        result = driver.run_until_exit() => result.map_err(anyhow::Error::new),
        result = &mut terminal_task => {
            terminal_joined = true;
            match result {
                Ok(Ok(())) => Ok(driver.stats()),
                Ok(Err(error)) => Err(error.into()),
                Err(error) => Err(error.into()),
            }
        }
    };
    stopped.store(true, std::sync::atomic::Ordering::Release);
    // Closing bounded receivers releases a producer blocked in send before joining it.
    drop(driver);
    timer_task.abort();
    let _ = timer_task.await;
    if !terminal_joined {
        let _ = terminal_task.await;
    }
    result
}

use tokio::sync::{mpsc, watch};

use crate::app::{Action, TerminalAction};
use crate::effect::EffectCompletion;

#[derive(Debug, Clone, PartialEq, Eq)]
// M4 freezes owned semantic Actions on the existing bounded terminal queue.
#[allow(clippy::large_enum_variant)]
pub enum RuntimeInput {
    Terminal(TerminalAction),
    Action(Action),
}

#[derive(Debug, Clone)]
pub struct RuntimeIngress {
    terminal_tx: mpsc::Sender<RuntimeInput>,
    service_tx: mpsc::Sender<ScopedServiceBatch>,
    timer_tx: watch::Sender<Option<TimerEvent>>,
}

#[derive(Debug)]
pub struct RuntimeQueues {
    pub terminal_rx: mpsc::Receiver<RuntimeInput>,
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
        self.terminal_tx
            .send(RuntimeInput::Terminal(action))
            .await
            .map_err(|error| mpsc::error::SendError(expect_terminal(error.0)))
    }

    pub fn try_send_terminal(
        &self,
        action: TerminalAction,
    ) -> Result<(), mpsc::error::TrySendError<TerminalAction>> {
        self.terminal_tx
            .try_send(RuntimeInput::Terminal(action))
            .map_err(map_terminal_try_send_error)
    }

    pub async fn send_action(
        &self,
        action: Action,
    ) -> Result<(), mpsc::error::SendError<RuntimeInput>> {
        self.terminal_tx.send(RuntimeInput::Action(action)).await
    }

    // The error must return the exact owned input that failed bounded delivery.
    #[allow(clippy::result_large_err)]
    pub fn try_send_action(
        &self,
        action: Action,
    ) -> Result<(), mpsc::error::TrySendError<RuntimeInput>> {
        self.terminal_tx.try_send(RuntimeInput::Action(action))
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

fn map_terminal_try_send_error(
    error: mpsc::error::TrySendError<RuntimeInput>,
) -> mpsc::error::TrySendError<TerminalAction> {
    match error {
        mpsc::error::TrySendError::Full(input) => {
            mpsc::error::TrySendError::Full(expect_terminal(input))
        }
        mpsc::error::TrySendError::Closed(input) => {
            mpsc::error::TrySendError::Closed(expect_terminal(input))
        }
    }
}

fn expect_terminal(input: RuntimeInput) -> TerminalAction {
    match input {
        RuntimeInput::Terminal(action) => action,
        RuntimeInput::Action(_) => unreachable!("terminal wrapper only sends terminal input"),
    }
}
