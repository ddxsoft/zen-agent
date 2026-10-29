use anyhow::{anyhow, bail, ensure, Result};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{validate_vector, EmbeddingBatch, EmbeddingIdentity, EmbeddingRequest};

#[derive(Debug, Clone, Copy, Default)]
pub struct EmbeddingRuntimeStatus {
    pub running: usize,
    pub queued: usize,
    pub unhealthy: bool,
    pub closing: bool,
    pub workers_started: usize,
    pub cancelled_native_errors: usize,
}
pub(super) struct RunCancellation {
    pub cancelled: AtomicBool,
    pub options: Mutex<Option<Arc<ort::session::RunOptions>>>,
}
impl RunCancellation {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            options: Mutex::new(None),
        }
    }
    pub fn terminate(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(options) = self.options.lock().unwrap().as_ref() {
            let _ = options.terminate();
        }
    }
}
pub(super) trait NativeRunner: Send + 'static {
    fn run(&mut self, input: &EmbeddingRequest, control: &RunCancellation)
        -> Result<Vec<Vec<f32>>>;
}
struct State {
    status: EmbeddingRuntimeStatus,
    active: Option<Arc<RunCancellation>>,
}
struct Shared {
    state: Mutex<State>,
    finished: AtomicBool,
    closing: CancellationToken,
}
struct Work {
    input: EmbeddingRequest,
    deadline: Instant,
    control: Arc<RunCancellation>,
    cancel: CancellationToken,
    reply: tokio::sync::oneshot::Sender<Result<EmbeddingBatch>>,
}
pub(super) struct BoundedWorker {
    identity: EmbeddingIdentity,
    shared: Arc<Shared>,
    sender: mpsc::SyncSender<Work>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}
struct CallGuard {
    shared: Arc<Shared>,
    control: Arc<RunCancellation>,
    cancel: CancellationToken,
    armed: bool,
}
impl Drop for CallGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.cancel.cancel();
        self.control.terminate();
        let mut state = self.shared.state.lock().unwrap();
        if state
            .active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, &self.control))
        {
            state.status.unhealthy = true;
        }
    }
}
impl BoundedWorker {
    pub fn start(identity: EmbeddingIdentity, mut runner: Box<dyn NativeRunner>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                status: EmbeddingRuntimeStatus::default(),
                active: None,
            }),
            finished: AtomicBool::new(false),
            closing: CancellationToken::new(),
        });
        let (sender, receiver) = mpsc::sync_channel::<Work>(2);
        let s = shared.clone();
        let id = identity.clone();
        let thread = std::thread::spawn(move || {
            s.state.lock().unwrap().status.workers_started += 1;
            loop {
                if s.closing.is_cancelled() {
                    break;
                }
                let work = match receiver.recv_timeout(Duration::from_millis(20)) {
                    Ok(work) => work,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => break,
                };
                {
                    let mut state = s.state.lock().unwrap();
                    state.status.queued -= 1;
                    if state.status.unhealthy
                        || state.status.closing
                        || work.cancel.is_cancelled()
                        || work.deadline <= Instant::now()
                    {
                        let _ = work.reply.send(Err(anyhow!("semantic.cancelled")));
                        continue;
                    }
                    state.status.running = 1;
                    state.active = Some(work.control.clone());
                }
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    runner.run(&work.input, &work.control)
                }))
                .unwrap_or_else(|_| Err(anyhow!("semantic.worker_panicked")))
                .and_then(|vectors| {
                    ensure!(
                        vectors.len() == work.input.texts.len(),
                        "semantic.output_count_invalid"
                    );
                    for vector in &vectors {
                        validate_vector(vector, id.dimensions)?;
                    }
                    Ok(EmbeddingBatch {
                        identity: id.clone(),
                        vectors,
                    })
                });
                {
                    let mut state = s.state.lock().unwrap();
                    if result.is_err() && work.control.cancelled.load(Ordering::SeqCst) {
                        state.status.cancelled_native_errors += 1;
                    }
                    if result.is_err() && !work.control.cancelled.load(Ordering::SeqCst) {
                        state.status.unhealthy = true;
                    }
                    state.status.running = 0;
                    state.active = None;
                }
                let result = if work.cancel.is_cancelled()
                    || work.control.cancelled.load(Ordering::SeqCst)
                {
                    Err(anyhow!("semantic.cancelled"))
                } else {
                    result
                };
                let _ = work.reply.send(result);
            }
            while let Ok(work) = receiver.try_recv() {
                s.state.lock().unwrap().status.queued -= 1;
                let _ = work.reply.send(Err(anyhow!("semantic.shutdown")));
            }
            s.finished.store(true, Ordering::SeqCst);
        });
        Self {
            identity,
            shared,
            sender,
            thread: Mutex::new(Some(thread)),
        }
    }
    pub fn status(&self) -> EmbeddingRuntimeStatus {
        self.shared.state.lock().unwrap().status
    }
    pub async fn embed(
        &self,
        input: EmbeddingRequest,
        deadline: Instant,
        cancel: CancellationToken,
    ) -> Result<EmbeddingBatch> {
        ensure!(
            !input.texts.is_empty()
                && input.texts.len() <= 8
                && input.texts.iter().all(|s| !s.trim().is_empty())
                && input.texts.iter().map(String::len).sum::<usize>() <= 256 * 1024,
            "semantic.input_budget_exceeded"
        );
        ensure!(deadline > Instant::now(), "semantic.deadline_exceeded");
        ensure!(!cancel.is_cancelled(), "semantic.cancelled");
        let child = cancel.child_token();
        let control = Arc::new(RunCancellation::new());
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        {
            let mut state = self.shared.state.lock().unwrap();
            ensure!(!state.status.unhealthy, "semantic.unhealthy");
            ensure!(!state.status.closing, "semantic.shutdown");
            ensure!(state.status.queued < 2, "semantic.queue_full");
            state.status.queued += 1;
        }
        let work = Work {
            input,
            deadline,
            control: control.clone(),
            cancel: child.clone(),
            reply: tx,
        };
        if self.sender.try_send(work).is_err() {
            self.shared.state.lock().unwrap().status.queued -= 1;
            bail!("semantic.queue_full");
        }
        let mut guard = CallGuard {
            shared: self.shared.clone(),
            control,
            cancel: child.clone(),
            armed: true,
        };
        tokio::select! {
            result=&mut rx => { guard.armed=false; let batch=result.map_err(|_| anyhow!("semantic.worker_unavailable"))??; ensure!(batch.identity==self.identity,"semantic.identity_mismatch"); Ok(batch) },
            _=child.cancelled()=>Err(anyhow!("semantic.cancelled")),
            _=self.shared.closing.cancelled()=>Err(anyhow!("semantic.shutdown")),
            _=tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))=>Err(anyhow!("semantic.deadline_exceeded")),
        }
    }
    pub async fn shutdown(&self, deadline: Instant) -> Result<()> {
        {
            let mut state = self.shared.state.lock().unwrap();
            state.status.closing = true;
            if let Some(active) = &state.active {
                active.terminate();
            }
        }
        self.shared.closing.cancel();
        while !self.shared.finished.load(Ordering::SeqCst) {
            if Instant::now() >= deadline {
                bail!("semantic.shutdown_unterminated");
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        if let Some(thread) = self.thread.lock().unwrap().take() {
            thread
                .join()
                .map_err(|_| anyhow!("semantic.worker_panicked"))?;
        }
        Ok(())
    }
}
impl Drop for BoundedWorker {
    fn drop(&mut self) {
        self.shared.closing.cancel();
        let state = self.shared.state.lock().unwrap();
        if let Some(active) = &state.active {
            active.terminate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};
    use zen_agent_domain::EmbeddingPurpose;
    struct BlockedRunner {
        entered: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    }
    impl NativeRunner for BlockedRunner {
        fn run(
            &mut self,
            input: &EmbeddingRequest,
            _control: &RunCancellation,
        ) -> Result<Vec<Vec<f32>>> {
            self.entered.send(())?;
            self.release.recv()?;
            let mut unit = vec![0.; 384];
            unit[0] = 1.;
            Ok(vec![unit; input.texts.len()])
        }
    }
    fn identity() -> EmbeddingIdentity {
        EmbeddingIdentity {
            model_id: "test/local".into(),
            model_revision: "a".repeat(40),
            weights_sha256: "a".repeat(64),
            tokenizer_sha256: "b".repeat(64),
            dimensions: 384,
            preprocessing_revision: 1,
            chunk_revision: 1,
            pooling_revision: 1,
            runtime_revision: "test-1".into(),
        }
    }
    fn input() -> EmbeddingRequest {
        EmbeddingRequest {
            purpose: EmbeddingPurpose::Query,
            texts: vec!["hello".into()],
        }
    }
    async fn wait_running(worker: &BoundedWorker) {
        let deadline = Instant::now() + Duration::from_secs(1);
        while worker.status().running != 1 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(worker.status().running, 1, "native worker did not start");
    }
    #[tokio::test]
    async fn embedding_runtime_bounded_queue_and_native_slot_survives_cancellation() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let worker = Arc::new(BoundedWorker::start(
            identity(),
            Box::new(BlockedRunner {
                entered: entered_tx,
                release: release_rx,
            }),
        ));
        let cancel = CancellationToken::new();
        let w = worker.clone();
        let c = cancel.clone();
        let first = tokio::spawn(async move {
            w.embed(input(), Instant::now() + Duration::from_secs(5), c)
                .await
        });
        wait_running(&worker).await;
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let mut pending = Vec::new();
        for _ in 0..2 {
            let w = worker.clone();
            pending.push(tokio::spawn(async move {
                w.embed(
                    input(),
                    Instant::now() + Duration::from_secs(5),
                    CancellationToken::new(),
                )
                .await
            }));
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        while worker.status().queued < 2 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(worker.status().queued, 2);
        assert!(worker
            .embed(
                input(),
                Instant::now() + Duration::from_secs(1),
                CancellationToken::new()
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("semantic.queue_full"));
        cancel.cancel();
        assert!(first.await.unwrap().is_err());
        assert_eq!(worker.status().running, 1);
        assert!(worker.status().unhealthy);
        for _ in 0..1000 {
            assert!(worker
                .embed(
                    input(),
                    Instant::now() + Duration::from_secs(1),
                    CancellationToken::new()
                )
                .await
                .is_err());
        }
        assert_eq!(worker.status().workers_started, 1);
        assert!(worker
            .shutdown(Instant::now() + Duration::from_millis(30))
            .await
            .is_err());
        assert_eq!(worker.status().running, 1);
        release_tx.send(()).unwrap();
        for item in pending {
            assert!(item.await.unwrap().is_err());
        }
        worker
            .shutdown(Instant::now() + Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(worker.status().running, 0);
    }
    #[tokio::test]
    async fn embedding_runtime_dropped_future_cancels_without_spawning_orphans() {
        let (release_tx, release_rx) = mpsc::channel();
        let (entered_tx2, _entered_rx2) = mpsc::channel();
        let worker = Arc::new(BoundedWorker::start(
            identity(),
            Box::new(BlockedRunner {
                entered: entered_tx2,
                release: release_rx,
            }),
        ));
        let w = worker.clone();
        let task = tokio::spawn(async move {
            w.embed(
                input(),
                Instant::now() + Duration::from_secs(5),
                CancellationToken::new(),
            )
            .await
        });
        wait_running(&worker).await;
        task.abort();
        let _ = task.await;
        assert!(worker.status().unhealthy);
        assert_eq!(worker.status().running, 1);
        release_tx.send(()).unwrap();
        worker
            .shutdown(Instant::now() + Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(worker.status().workers_started, 1);
    }
}
