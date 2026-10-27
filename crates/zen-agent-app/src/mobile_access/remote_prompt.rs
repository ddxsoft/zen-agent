use crate::{
    app::{
        composition::RuntimeArchitecture, contracts::PromptSubmitExecutor,
        core_types::PreparedPromptSubmit,
    },
    session::api::{SubmitPromptResult, TrustedIngressContext},
};
use anyhow::{anyhow, Result};
use futures::FutureExt;
use std::panic::AssertUnwindSafe;
use zen_agent_domain::ExecutionOrigin;

/// Server-created, non-deserializable handle. Admission does not start execution.
pub struct RemotePromptAdmission {
    pub(crate) host: RuntimeArchitecture,
    pub(crate) prepared: Option<PreparedPromptSubmit>,
    pub(crate) ack: SubmitPromptResult,
    pub(crate) ingress: TrustedIngressContext,
}
impl RemotePromptAdmission {
    pub(crate) fn restrict_output_generation(mut self) -> Self {
        use crate::app::core_types::{PreparedTaskSubmitBranch, PromptExecutionMode};
        if let Some(p) = self.prepared.as_mut() {
            p.prompt_mode = PromptExecutionMode::DraftOnlyNoTools;
            p.branch = PreparedTaskSubmitBranch::Model;
            let c = &mut p.prompt_context;
            c.frontier_policy = None;
            c.frontier_invocation = None;
            c.compressed_block = None;
            c.checkpoint_block = None;
            c.checkpoint_layer = None;
            c.checkpoint_source_range = None;
            c.replay_events.clear();
            c.through_sequence_no = None;
            c.latest_sequence_no = 0;
            c.used_persisted_projection = false;
            c.projection_source = "explicit_output_material".into();
            c.source_first_sequence_no = None;
            c.source_last_sequence_no = None;
            c.source_event_count = 0;
            c.compression_reason = None;
        }
        self
    }
    pub fn turn_id(&self) -> &str {
        &self.ack.turn_id
    }
    pub(crate) fn witness(&self) -> crate::session::cancellation::TurnExecutionContext {
        self.prepared
            .as_ref()
            .expect("unconsumed admission")
            .turn_context
            .clone()
    }
    pub(crate) fn task_id(&self) -> &str {
        &self.ack.task_id
    }
    pub fn origin(&self) -> ExecutionOrigin {
        self.ingress.origin().expect("validated remote origin")
    }
    pub async fn run(mut self) -> Result<SubmitPromptResult> {
        let prepared = self
            .prepared
            .take()
            .ok_or_else(|| anyhow!("remote.prompt.already_consumed"))?;
        let recovery = prepared.clone();
        let result = AssertUnwindSafe(self.host.execute_remote_prepared(prepared))
            .catch_unwind()
            .await;
        let result = result.unwrap_or_else(|_| Err(anyhow!("remote.prompt.execution_panicked")));
        if result.is_err() && !recovery.turn_context.is_cancelled() {
            self.host
                .fail_prompt_continuation(recovery, "remote continuation failed")
                .await?;
        }
        result
    }
    pub(crate) async fn discard(mut self) -> Result<()> {
        if let Some(prepared) = self.prepared.take() {
            self.host
                .fail_prompt_continuation(prepared, "remote admission not committed")
                .await?;
        }
        Ok(())
    }
}
impl Drop for RemotePromptAdmission {
    fn drop(&mut self) {
        if let Some(prepared) = self.prepared.as_ref() {
            prepared.turn_context.quarantine();
        }
    }
}
