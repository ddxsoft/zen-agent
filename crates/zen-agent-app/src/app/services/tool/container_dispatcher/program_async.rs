//! Dispatch of the managed-async control tools (`native.program.poll` and
//! `native.program.cancel`).
//!
//! Both tools are strictly session-scoped: the workspace/session pair always
//! comes from the persisted `SessionRecord`, never from model input, so a handle
//! id leaked from another session resolves to `program.handle_not_found`.
//!
//! They also repeat the managed-program execution-time guards, so a model that
//! names the tool directly (bypassing catalog visibility) is still rejected in
//! the team edition and for a non-local origin.

use anyhow::{anyhow, Result};
use serde::Deserialize;

use zen_agent_domain::SessionRecord;
use zen_agent_ports::ToolExecutionResult;

use crate::app::program_async_manager::{
    AsyncProgramCancelOutcome, AsyncProgramPollResult, DEFAULT_POLL_WAIT_SECS,
    MAX_POLL_WAIT_SECS,
};

use super::super::ToolService;

/// Maximum accepted `handle_id` length, matching the port-side validation.
const MAX_HANDLE_ID_BYTES: usize = 128;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedProgramPollInput {
    handle_id: String,
    #[serde(default)]
    wait_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedProgramCancelInput {
    handle_id: String,
}

fn validate_handle_id(handle_id: &str) -> Result<()> {
    anyhow::ensure!(
        !handle_id.is_empty()
            && handle_id.len() <= MAX_HANDLE_ID_BYTES
            && handle_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
        "program.handle_invalid"
    );
    Ok(())
}

impl ToolService {
    /// Repeats the managed-program admission guards at execution time: the
    /// control tools exist only in the personal edition and for a local-capable
    /// origin, no matter how the tool was reached.
    pub(super) async fn ensure_fixed_program_control_allowed(
        &self,
        session: &SessionRecord,
    ) -> Result<()> {
        anyhow::ensure!(
            self.session_workspace.is_none() && !self.deps.team_enforced,
            "program.team_edition_denied"
        );
        anyhow::ensure!(
            self.fixed_program_origin_allowed(&session.session_id)
                .await,
            "program.origin_denied"
        );
        Ok(())
    }

    /// Serves `native.program.poll`: one bounded wait over a handle owned by the
    /// calling session, with the newest redacted progress lines.
    pub(crate) async fn execute_program_poll(
        &self,
        session: &SessionRecord,
        input_json: &str,
    ) -> Result<ToolExecutionResult> {
        self.ensure_fixed_program_control_allowed(session).await?;
        let input: FixedProgramPollInput =
            serde_json::from_str(input_json).map_err(|_| anyhow!("program.input_invalid"))?;
        validate_handle_id(&input.handle_id)?;
        let wait_secs = input
            .wait_secs
            .unwrap_or(DEFAULT_POLL_WAIT_SECS)
            .min(MAX_POLL_WAIT_SECS);
        let workspace_id = session.workspace_id.clone();
        let session_id = session.session_id.0.to_string();
        let polled = self
            .deps
            .program_async_manager
            .poll_handle(&workspace_id, &session_id, &input.handle_id, wait_secs)
            .await?;
        let payload = match polled {
            AsyncProgramPollResult::Running {
                handle_id,
                run_id,
                elapsed_ms,
                progress_tail,
                throttled,
            } => serde_json::json!({
                "contract_kind": "fixed_program_poll/v1",
                "outcome": "running",
                "handle_id": handle_id,
                "run_id": run_id,
                "elapsed_ms": elapsed_ms,
                "progress_tail": progress_tail,
                "throttled": throttled,
                "content_trust": "untrusted_external_tool_output",
            }),
            AsyncProgramPollResult::Finished { result_json } => {
                // The terminal projection is handed back verbatim so the model
                // sees exactly the documented `fixed_program_result/v1` shape.
                let result = serde_json::from_str::<serde_json::Value>(&result_json)
                    .unwrap_or(serde_json::Value::String(result_json));
                serde_json::json!({
                    "contract_kind": "fixed_program_poll/v1",
                    "outcome": "finished",
                    "handle_id": input.handle_id,
                    "result": result,
                    "content_trust": "untrusted_external_tool_output",
                })
            }
        };
        Ok(ToolExecutionResult::succeeded(payload.to_string()))
    }

    /// Serves `native.program.cancel`: graceful interrupt of a handle owned by
    /// the calling session, waiting (bounded) for its ledger row to close.
    pub(crate) async fn execute_program_cancel(
        &self,
        session: &SessionRecord,
        input_json: &str,
    ) -> Result<ToolExecutionResult> {
        self.ensure_fixed_program_control_allowed(session).await?;
        let input: FixedProgramCancelInput =
            serde_json::from_str(input_json).map_err(|_| anyhow!("program.input_invalid"))?;
        validate_handle_id(&input.handle_id)?;
        let workspace_id = session.workspace_id.clone();
        let session_id = session.session_id.0.to_string();
        let outcome = self
            .deps
            .program_async_manager
            .cancel_handle(&workspace_id, &session_id, &input.handle_id)
            .await?;
        let payload = match outcome {
            AsyncProgramCancelOutcome::Interrupted => serde_json::json!({
                "contract_kind": "fixed_program_cancel/v1",
                "handle_id": input.handle_id,
                "outcome": "interrupted",
                "content_trust": "untrusted_external_tool_output",
            }),
            AsyncProgramCancelOutcome::AlreadyFinished { result_json } => {
                let mut payload = serde_json::json!({
                    "contract_kind": "fixed_program_cancel/v1",
                    "handle_id": input.handle_id,
                    "outcome": "already_finished",
                    "content_trust": "untrusted_external_tool_output",
                });
                if let Some(result_json) = result_json {
                    payload["result"] = serde_json::from_str::<serde_json::Value>(&result_json)
                        .unwrap_or(serde_json::Value::String(result_json));
                }
                payload
            }
        };
        Ok(ToolExecutionResult::succeeded(payload.to_string()))
    }
}
