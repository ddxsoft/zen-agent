//! A process-owned, bounded execution gate shared by direct and Agent calls.
use std::{
    future::Future,
    sync::{Arc, Mutex},
};
use tokio::sync::{oneshot, Semaphore};
use tokio_util::task::TaskTracker;
use zen_agent_domain::mobile_access::AccessError;
use zen_agent_ports::ToolExecutionResult;
#[derive(Clone)]
pub struct ToolExecutionGate {
    slots: Arc<Semaphore>,
    tracker: TaskTracker,
    accepting: Arc<Mutex<bool>>,
}
impl Default for ToolExecutionGate {
    fn default() -> Self {
        Self {
            slots: Arc::new(Semaphore::new(2)),
            tracker: TaskTracker::new(),
            accepting: Arc::new(Mutex::new(true)),
        }
    }
}
impl ToolExecutionGate {
    pub fn inflight(&self) -> usize {
        self.tracker.len()
    }
    pub fn close(&self) {
        if let Ok(mut accepting) = self.accepting.lock() {
            *accepting = false;
            self.tracker.close();
        }
    }
    pub async fn drain(&self) {
        self.close();
        self.tracker.wait().await;
    }
    pub async fn run<F>(&self, future: F) -> anyhow::Result<ToolExecutionResult>
    where
        F: Future<Output = anyhow::Result<ToolExecutionResult>> + Send + 'static,
    {
        let receiver = {
            let accepting = self
                .accepting
                .lock()
                .map_err(|_| AccessError::unavailable())?;
            if !*accepting {
                return Err(AccessError::unavailable().into());
            }
            let permit = self
                .slots
                .clone()
                .try_acquire_owned()
                .map_err(|_| AccessError::new("tool_capacity", 429, true))?;
            let (sender, receiver) = oneshot::channel();
            self.tracker.spawn(async move {
                let _permit = permit;
                let result = future.await;
                let _ = sender.send(result);
            });
            receiver
        };
        receiver.await.map_err(|_| AccessError::unavailable())?
    }
}
