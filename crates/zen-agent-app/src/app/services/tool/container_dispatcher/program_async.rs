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
/// Maximum handles accepted by one `handle_ids` wait-any poll.
const MAX_POLL_BATCH_HANDLES: usize = 4;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedProgramPollInput {
    #[serde(default)]
    handle_id: Option<String>,
    #[serde(default)]
    handle_ids: Option<Vec<String>>,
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

/// Resolves the poll input into either the single-handle or batch wait form.
/// Returns `(handle_ids, is_batch)`; missing/both-duplicate arguments fail with
/// `program.input_invalid`.
fn resolve_poll_handles(input: &FixedProgramPollInput) -> Result<(Vec<String>, bool)> {
    match (&input.handle_id, &input.handle_ids) {
        (Some(handle_id), None) => {
            validate_handle_id(handle_id)?;
            Ok((vec![handle_id.clone()], false))
        }
        (None, Some(handle_ids)) => {
            anyhow::ensure!(
                !handle_ids.is_empty() && handle_ids.len() <= MAX_POLL_BATCH_HANDLES,
                "program.input_invalid"
            );
            let mut seen = std::collections::HashSet::with_capacity(handle_ids.len());
            for handle_id in handle_ids {
                validate_handle_id(handle_id)?;
                anyhow::ensure!(seen.insert(handle_id.as_str()), "program.input_invalid");
            }
            Ok((handle_ids.clone(), true))
        }
        _ => Err(anyhow!("program.input_invalid")),
    }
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
    /// calling session, with the newest redacted progress lines. Passing
    /// `handle_ids` waits on up to four handles and returns as soon as any one
    /// reaches a terminal state.
    pub(crate) async fn execute_program_poll(
        &self,
        session: &SessionRecord,
        input_json: &str,
    ) -> Result<ToolExecutionResult> {
        self.ensure_fixed_program_control_allowed(session).await?;
        let input: FixedProgramPollInput =
            serde_json::from_str(input_json).map_err(|_| anyhow!("program.input_invalid"))?;
        let (handles, is_batch) = resolve_poll_handles(&input)?;
        let wait_secs = input
            .wait_secs
            .unwrap_or(DEFAULT_POLL_WAIT_SECS)
            .min(MAX_POLL_WAIT_SECS);
        let workspace_id = session.workspace_id.clone();
        let session_id = session.session_id.0.to_string();
        let payload = if is_batch {
            let snapshot = self
                .deps
                .program_async_manager
                .poll_handles_wait_any(&workspace_id, &session_id, &handles, wait_secs)
                .await?;
            let completed = snapshot
                .completed
                .iter()
                .map(|entry| {
                    let mut item = serde_json::json!({
                        "handle_id": entry.handle_id,
                        "run_id": entry.run_id,
                    });
                    if let Some(result_json) = entry.result_json.as_deref() {
                        item["result"] = serde_json::from_str::<serde_json::Value>(result_json)
                            .unwrap_or(serde_json::Value::String(result_json.to_owned()));
                    }
                    if let Some(error) = entry.error.as_deref() {
                        item["error"] = serde_json::Value::String(error.to_owned());
                    }
                    item
                })
                .collect::<Vec<_>>();
            let running = snapshot
                .running
                .iter()
                .map(|entry| {
                    serde_json::json!({
                        "handle_id": entry.handle_id,
                        "run_id": entry.run_id,
                        "elapsed_ms": entry.elapsed_ms,
                        "progress_tail": entry.progress_tail,
                        "throttled": entry.throttled,
                    })
                })
                .collect::<Vec<_>>();
            serde_json::json!({
                "contract_kind": "fixed_program_poll_batch/v1",
                "outcome": if snapshot.completed.is_empty() { "running" } else { "finished" },
                "completed": completed,
                "running": running,
                "content_trust": "untrusted_external_tool_output",
            })
        } else {
            let handle_id = &handles[0];
            let polled = self
                .deps
                .program_async_manager
                .poll_handle(&workspace_id, &session_id, handle_id, wait_secs)
                .await?;
            match polled {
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
                        "handle_id": handle_id,
                        "result": result,
                        "content_trust": "untrusted_external_tool_output",
                    })
                }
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
