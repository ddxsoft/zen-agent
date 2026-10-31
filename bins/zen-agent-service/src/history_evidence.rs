//! Opt-in local history indexing. One worker, shared with the guarded tool runtime.
use anyhow::Result;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{RuntimeBuilder, RuntimeHistoryDeps};
use zen_agent_core::HistoryEvidenceConfig;

pub struct PreparedHistoryEvidence {
    pub deps: Option<RuntimeHistoryDeps>,
}
pub fn prepare(
    config: &HistoryEvidenceConfig,
    store: SqliteRuntimeStateStore,
) -> PreparedHistoryEvidence {
    PreparedHistoryEvidence {
        deps: config
            .enabled
            .then(|| RuntimeHistoryDeps::new(Arc::new(store), config.clone())),
    }
}
impl PreparedHistoryEvidence {
    pub fn apply(&self, builder: RuntimeBuilder) -> RuntimeBuilder {
        match &self.deps {
            Some(deps) => builder.with_history_deps(deps.clone()),
            None => builder,
        }
    }
    pub fn start(&self) -> Option<Arc<HistoryEvidenceSupervisor>> {
        let deps = self.deps.clone()?;
        let cancel = CancellationToken::new();
        let work_cancel = cancel.clone();
        let work = deps.clone();
        let task = tokio::spawn(async move { work.run(work_cancel).await });
        Some(Arc::new(HistoryEvidenceSupervisor {
            deps,
            cancel,
            task: Mutex::new(Some(task)),
        }))
    }
}
pub struct HistoryEvidenceSupervisor {
    deps: RuntimeHistoryDeps,
    cancel: CancellationToken,
    task: Mutex<Option<tokio::task::JoinHandle<Result<()>>>>,
}
impl HistoryEvidenceSupervisor {
    pub fn is_ready(&self) -> bool {
        self.deps.is_ready()
    }
    pub fn stop(&self) {
        self.deps.disable();
        self.cancel.cancel();
    }
    pub async fn shutdown(&self) -> Result<()> {
        self.stop();
        let task = self.task.lock().unwrap().take();
        if let Some(mut task) = task {
            match tokio::time::timeout(std::time::Duration::from_secs(5), &mut task).await {
                Ok(result) => result??,
                Err(_) => {
                    task.abort();
                    let _ = task.await;
                    anyhow::bail!("history.shutdown_aborted");
                }
            }
        }
        Ok(())
    }
}
impl Drop for HistoryEvidenceSupervisor {
    fn drop(&mut self) {
        self.stop();
        if let Some(task) = self.task.lock().unwrap().take() {
            task.abort();
        }
    }
}
