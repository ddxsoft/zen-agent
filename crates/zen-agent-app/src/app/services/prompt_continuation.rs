use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;

use super::prompt_execution::{AdmittedForegroundPrompt, PromptExecutionEngine};
use crate::app::contracts::PromptSubmitExecutor;
use crate::session::api::SubmitPromptDispatchMode;

#[async_trait]
pub(crate) trait PromptContinuationScheduler: Send + Sync {
    async fn dispatch_after_admit(
        &self,
        executor: &dyn PromptSubmitExecutor,
        engine: &PromptExecutionEngine,
        admitted: AdmittedForegroundPrompt,
    ) -> Result<crate::session::api::SubmitPromptResult>;
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct InlinePromptContinuationScheduler;

#[async_trait]
impl PromptContinuationScheduler for InlinePromptContinuationScheduler {
    async fn dispatch_after_admit(
        &self,
        executor: &dyn PromptSubmitExecutor,
        engine: &PromptExecutionEngine,
        admitted: AdmittedForegroundPrompt,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let _mode = admitted.mode;
        engine
            .execute_prepared_task_submit_for_scheduler(executor, admitted.prepared)
            .await
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ModeAwarePromptContinuationScheduler;

impl ModeAwarePromptContinuationScheduler {
    pub async fn dispatch<H>(
        &self,
        host: H,
        engine: Arc<PromptExecutionEngine>,
        admitted: AdmittedForegroundPrompt,
    ) -> Result<crate::session::api::SubmitPromptResult>
    where
        H: PromptSubmitExecutor + Clone + Send + Sync + 'static,
    {
        match admitted.mode {
            SubmitPromptDispatchMode::SyncQuiescent => {
                engine
                    .execute_prepared_task_submit_for_scheduler(&host, admitted.prepared)
                    .await
            }
            SubmitPromptDispatchMode::AckOnAccept => {
                let ack = admitted.ack;
                let prepared = admitted.prepared;
                let engine = engine.clone();
                let host = host.clone();
                tokio::spawn(async move {
                    if let Err(error) = engine
                        .execute_prepared_task_submit_for_scheduler(&host, prepared)
                        .await
                    {
                        tracing::warn!(
                            error = %error,
                            "ack_on_accept continuation ended with error"
                        );
                    }
                });
                Ok(ack)
            }
        }
    }
}
