use tokio::sync::mpsc;

use super::EffectCompletion;

pub const COMPLETION_CHANNEL_CAPACITY: usize = 128;

#[derive(Debug, Clone)]
pub struct EffectExecutor {
    completion_tx: mpsc::Sender<EffectCompletion>,
}

impl EffectExecutor {
    pub fn new() -> (Self, mpsc::Receiver<EffectCompletion>) {
        let (completion_tx, completion_rx) = mpsc::channel(COMPLETION_CHANNEL_CAPACITY);
        (Self { completion_tx }, completion_rx)
    }

    pub fn try_complete(
        &self,
        completion: EffectCompletion,
    ) -> Result<(), mpsc::error::TrySendError<EffectCompletion>> {
        self.completion_tx.try_send(completion)
    }

    pub async fn complete(
        &self,
        completion: EffectCompletion,
    ) -> Result<(), mpsc::error::SendError<EffectCompletion>> {
        self.completion_tx.send(completion).await
    }
}
