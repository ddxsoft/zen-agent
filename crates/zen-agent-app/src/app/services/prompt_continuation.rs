use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;

use super::prompt_execution::{AdmittedForegroundPrompt, PromptExecutionEngine};
use crate::app::contracts::PromptSubmitExecutor;
use crate::session::api::SubmitPromptDispatchMode;

async fn capture_continuation_result<F, T>(future: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T>> + Send + 'static,
    T: Send + 'static,
{
    match tokio::spawn(future).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(error.to_string()),
        Err(error) => Err(format!("continuation panicked or was cancelled: {error}")),
    }
}

fn should_finalize_continuation_error(reason: &str, cancellation_requested: bool) -> bool {
    !cancellation_requested && reason != "turn.cancelled"
}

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
                let recovery = prepared.clone();
                let engine = engine.clone();
                let host = host.clone();
                tokio::spawn(async move {
                    let execution_host = host.clone();
                    let result = capture_continuation_result(async move {
                        engine
                            .execute_prepared_task_submit_for_scheduler(&execution_host, prepared)
                            .await
                    })
                    .await;
                    if let Err(reason) = result {
                        tracing::warn!(
                            error = %reason,
                            "ack_on_accept continuation ended with error"
                        );
                        if should_finalize_continuation_error(
                            &reason,
                            recovery.turn_context.is_cancelled(),
                        ) {
                            if let Err(finalize_error) =
                                host.fail_prompt_continuation(recovery, &reason).await
                            {
                                tracing::error!(
                                    error = %finalize_error,
                                    "failed to persist ack_on_accept continuation failure"
                                );
                            }
                        }
                    }
                });
                Ok(ack)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{capture_continuation_result, should_finalize_continuation_error};

    #[tokio::test]
    async fn continuation_panics_are_captured() {
        let error = capture_continuation_result(async {
            panic!("continuation panic");
            #[allow(unreachable_code)]
            Ok::<(), anyhow::Error>(())
        })
        .await
        .expect_err("panic must become a continuation error");

        assert!(error.contains("panicked"), "got {error}");
    }

    #[test]
    fn cancellation_errors_are_left_to_the_cancel_owner() {
        assert!(!should_finalize_continuation_error("turn.cancelled", true));
        assert!(!should_finalize_continuation_error(
            "provider unavailable",
            true
        ));
        assert!(should_finalize_continuation_error(
            "provider unavailable",
            false
        ));
    }
}
