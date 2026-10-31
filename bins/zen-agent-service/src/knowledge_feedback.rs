//! Opt-in feedback composition; one bounded maintenance batch per tick.
use anyhow::Result;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{RuntimeBuilder, RuntimeKnowledgeFeedbackDeps};
use zen_agent_core::KnowledgeFeedbackConfig;
use zen_agent_ports::KnowledgeFeedbackStorePort;

pub struct PreparedKnowledgeFeedback {
    pub deps: Option<RuntimeKnowledgeFeedbackDeps>,
    store: SqliteRuntimeStateStore,
}
pub async fn prepare(
    config: &KnowledgeFeedbackConfig,
    store: SqliteRuntimeStateStore,
) -> PreparedKnowledgeFeedback {
    let deps = if config.enabled {
        if store
            .set_retention_days(config.retention_days)
            .await
            .is_ok()
        {
            let deps = RuntimeKnowledgeFeedbackDeps::new(Arc::new(store.clone()));
            deps.set_enabled(true).await;
            Some(deps)
        } else {
            tracing::warn!(reason_code = "knowledge.feedback_store_unavailable");
            None
        }
    } else {
        None
    };
    PreparedKnowledgeFeedback { deps, store }
}
impl PreparedKnowledgeFeedback {
    pub fn apply(&self, builder: RuntimeBuilder) -> RuntimeBuilder {
        match &self.deps {
            Some(deps) => builder.with_knowledge_feedback_deps(deps.clone()),
            None => builder,
        }
    }
    pub fn start(&self) -> Option<Arc<KnowledgeFeedbackSupervisor>> {
        let deps = self.deps.clone()?;
        let work = deps.clone();
        let store = self.store.clone();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let task = tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _=stop.cancelled()=>break,
                    _=tick.tick()=>{
                        let result=tokio::select! {
                            _=stop.cancelled()=>break,
                            r=tokio::time::timeout(std::time::Duration::from_secs(2),store.prune(time::OffsetDateTime::now_utc(),500))=>r,
                        };
                        if !matches!(result,Ok(Ok(_))) {tracing::warn!(reason_code="knowledge.feedback_prune_failed");}
                    }
                }
            }
            work.set_enabled(false).await;
        });
        Some(Arc::new(KnowledgeFeedbackSupervisor {
            deps,
            cancel,
            task: Mutex::new(Some(task)),
        }))
    }
}
pub struct KnowledgeFeedbackSupervisor {
    deps: RuntimeKnowledgeFeedbackDeps,
    cancel: CancellationToken,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
impl KnowledgeFeedbackSupervisor {
    pub fn stop(&self) {
        self.deps.stop_admission();
        self.cancel.cancel();
    }
    pub async fn shutdown(&self) -> Result<()> {
        self.stop();
        let task = self.task.lock().unwrap().take();
        if let Some(mut task) = task {
            match tokio::time::timeout(std::time::Duration::from_secs(5), &mut task).await {
                Ok(result) => result?,
                Err(_) => {
                    task.abort();
                    let _ = task.await;
                    anyhow::bail!("knowledge.feedback_shutdown_aborted");
                }
            }
        }
        self.deps.set_enabled(false).await;
        Ok(())
    }
}
impl Drop for KnowledgeFeedbackSupervisor {
    fn drop(&mut self) {
        self.stop();
        if let Some(task) = self.task.lock().unwrap().take() {
            task.abort();
        }
    }
}
