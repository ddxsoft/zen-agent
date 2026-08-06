use anyhow::Result;
use async_trait::async_trait;

use super::prompt_execution::{AdmittedForegroundPrompt, PromptExecutionEngine};
use crate::app::contracts::PromptSubmitExecutor;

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
