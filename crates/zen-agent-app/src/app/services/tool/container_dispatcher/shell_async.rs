//! Dispatch of the background shell control tools (`native.shell.poll` and
//! `native.shell.cancel`).
//!
//! Both tools are strictly session-scoped: the workspace/session pair always
//! comes from the persisted `SessionRecord`, never from model input, so a handle
//! id leaked from another session resolves to `shell.handle_not_found`.
//!
//! They also repeat the native-shell execution-time guards, so a model that
//! names the tool directly (bypassing catalog visibility and the Plan Mode
//! interceptor) is still rejected in the team edition, on a non-native backend,
//! and for a non-interactive origin.

use anyhow::{anyhow, Result};
use serde::Deserialize;

use zen_agent_adapters::MAX_POLL_BATCH_HANDLES;
use zen_agent_domain::{
    SessionRecord, DEFAULT_SHELL_CANCEL_WAIT_SECS, MAX_SHELL_CANCEL_WAIT_SECS,
};
use zen_agent_ports::ToolExecutionResult;

use crate::app::shell_async_manager::{
    ShellAsyncRunManager, ShellCancelOutcome, ShellPollBatchSnapshot, ShellPollResult,
    ShellProgressLine, ShellRunTerminal, DEFAULT_SHELL_POLL_WAIT_SECS, MAX_SHELL_POLL_WAIT_SECS,
};

use super::super::ToolService;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShellPollInput {
    #[serde(default)]
    handle_id: Option<String>,
    #[serde(default)]
    handle_ids: Option<Vec<String>>,
    #[serde(default)]
    wait_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShellCancelInput {
    handle_id: String,
    #[serde(default)]
    wait_secs: Option<u64>,
}

/// Enforces the shared handle id namespace `^sh_[A-Za-z0-9_-]{1,96}$`.
fn validate_shell_handle_id(handle_id: &str) -> Result<()> {
    anyhow::ensure!(
        ShellAsyncRunManager::is_valid_handle_id(handle_id),
        "shell.input_invalid"
    );
    Ok(())
}

/// Resolves the poll input into either the single-handle or batch wait form.
/// Returns `(handle_ids, is_batch)`; missing, duplicated, or over-limit
/// arguments fail with `shell.input_invalid`.
fn resolve_poll_handles(input: &ShellPollInput) -> Result<(Vec<String>, bool)> {
    match (&input.handle_id, &input.handle_ids) {
        (Some(handle_id), None) => {
            validate_shell_handle_id(handle_id)?;
            Ok((vec![handle_id.clone()], false))
        }
        (None, Some(handle_ids)) => {
            anyhow::ensure!(
                !handle_ids.is_empty() && handle_ids.len() <= MAX_POLL_BATCH_HANDLES,
                "shell.input_invalid"
            );
            let mut seen = std::collections::HashSet::with_capacity(handle_ids.len());
            for handle_id in handle_ids {
                validate_shell_handle_id(handle_id)?;
                anyhow::ensure!(seen.insert(handle_id.as_str()), "shell.input_invalid");
            }
            Ok((handle_ids.clone(), true))
        }
        _ => Err(anyhow!("shell.input_invalid")),
    }
}

fn progress_tail_json(progress_tail: &[ShellProgressLine]) -> Vec<serde_json::Value> {
    progress_tail
        .iter()
        .map(|line| {
            serde_json::json!({
                "stream": line.stream,
                "elapsed_ms": line.elapsed_ms,
                "line": line.line,
            })
        })
        .collect()
}

/// Inserts the terminal fields shared by `shell_poll/v1` and the batch
/// `completed[*]` rows.
fn insert_terminal_fields(target: &mut serde_json::Value, terminal: &ShellRunTerminal) {
    target["status"] = serde_json::json!(terminal.status);
    target["exit_code"] = serde_json::json!(terminal.exit_code);
    target["elapsed_ms"] = serde_json::json!(terminal.elapsed_ms);
    target["stdout"] = serde_json::json!(terminal.stdout);
    target["stderr"] = serde_json::json!(terminal.stderr);
    if let Some(artifacts) = terminal.output_artifacts.as_ref() {
        if let Ok(value) = serde_json::to_value(artifacts) {
            target["output_artifacts"] = value;
        }
    } else if let Some(artifact_id) = terminal.artifact_id.as_deref() {
        target["output_artifacts"] = serde_json::json!({ "artifact_id": artifact_id });
    }
    if terminal.output_artifacts_unavailable {
        target["output_artifacts_unavailable"] = serde_json::json!(true);
    }
    if let Some(family) = terminal.execpolicy_family.as_deref() {
        target["execpolicy_family"] = serde_json::json!(family);
    }
    if let Some(error) = terminal.error.as_deref() {
        target["error"] = serde_json::json!(error);
    }
}

fn single_poll_payload(polled: ShellPollResult) -> serde_json::Value {
    match polled {
        ShellPollResult::Running {
            handle_id,
            command_preview,
            cwd_relative,
            elapsed_ms,
            progress_tail,
            throttled,
        } => serde_json::json!({
            "contract_kind": "shell_poll/v1",
            "status": "running",
            "handle_id": handle_id,
            "command_preview": command_preview,
            "cwd_relative": cwd_relative,
            "elapsed_ms": elapsed_ms,
            "throttled": throttled,
            "progress_tail": progress_tail_json(&progress_tail),
            "content_trust": "untrusted_external_tool_output",
        }),
        ShellPollResult::Terminal {
            handle_id,
            command_preview,
            cwd_relative,
            terminal,
        } => {
            let mut payload = serde_json::json!({
                "contract_kind": "shell_poll/v1",
                "handle_id": handle_id,
                "command_preview": command_preview,
                "cwd_relative": cwd_relative,
                "content_trust": "untrusted_external_tool_output",
            });
            insert_terminal_fields(&mut payload, &terminal);
            payload
        }
    }
}

fn batch_poll_payload(snapshot: ShellPollBatchSnapshot) -> serde_json::Value {
    let throttled = snapshot.running.iter().any(|entry| entry.throttled);
    let completed = snapshot
        .completed
        .iter()
        .map(|entry| {
            let mut row = serde_json::json!({
                "handle_id": entry.handle_id,
                "command_preview": entry.command_preview,
                "cwd_relative": entry.cwd_relative,
            });
            insert_terminal_fields(&mut row, &entry.terminal);
            row
        })
        .collect::<Vec<_>>();
    let running = snapshot
        .running
        .iter()
        .map(|entry| {
            serde_json::json!({
                "handle_id": entry.handle_id,
                "command_preview": entry.command_preview,
                "cwd_relative": entry.cwd_relative,
                "elapsed_ms": entry.elapsed_ms,
                "throttled": entry.throttled,
                "progress_tail": progress_tail_json(&entry.progress_tail),
            })
        })
        .collect::<Vec<_>>();
    let mut payload = serde_json::json!({
        "contract_kind": "shell_poll_batch/v1",
        "throttled": throttled,
        "completed": completed,
        "running": running,
        "content_trust": "untrusted_external_tool_output",
    });
    if !snapshot.lost.is_empty() {
        payload["lost"] = serde_json::json!(snapshot
            .lost
            .iter()
            .map(|entry| serde_json::json!({
                "handle_id": entry.handle_id,
                "error": "shell.async_handle_lost",
            }))
            .collect::<Vec<_>>());
    }
    payload
}

fn cancel_payload(handle_id: &str, outcome: ShellCancelOutcome) -> serde_json::Value {
    match outcome {
        ShellCancelOutcome::Terminal(terminal) => {
            let mut payload = serde_json::json!({
                "contract_kind": "shell_cancel/v1",
                "handle_id": handle_id,
                "status": terminal.status,
                "elapsed_ms": terminal.elapsed_ms,
                "content_trust": "untrusted_external_tool_output",
            });
            if let Some(exit_code) = terminal.exit_code {
                payload["exit_code"] = serde_json::json!(exit_code);
            }
            if let Some(artifacts) = terminal.output_artifacts.as_ref() {
                if let Ok(value) = serde_json::to_value(artifacts) {
                    payload["output_artifacts"] = value;
                }
            } else if let Some(artifact_id) = terminal.artifact_id.as_deref() {
                payload["output_artifacts"] = serde_json::json!({ "artifact_id": artifact_id });
            }
            if terminal.output_artifacts_unavailable {
                payload["output_artifacts_unavailable"] = serde_json::json!(true);
            }
            if let Some(error) = terminal.error.as_deref() {
                payload["error"] = serde_json::json!(error);
            }
            payload
        }
        ShellCancelOutcome::Cancelling { elapsed_ms } => serde_json::json!({
            "contract_kind": "shell_cancel/v1",
            "handle_id": handle_id,
            "status": "cancelling",
            "elapsed_ms": elapsed_ms,
            "content_trust": "untrusted_external_tool_output",
        }),
    }
}

impl ToolService {
    /// Repeats the background-shell admission guards at execution time: the
    /// controls exist only in the personal edition (no team session workspace),
    /// on a native local backend, and for an interactive local/ACP origin, no
    /// matter how the tool was reached.
    pub(super) async fn ensure_shell_async_control_allowed(
        &self,
        session: &SessionRecord,
    ) -> Result<()> {
        anyhow::ensure!(
            self.session_workspace.is_none() && !self.deps.team_enforced,
            "shell.team_edition_denied"
        );
        anyhow::ensure!(
            self.fixed_program_backend_is_native_local().await,
            "shell.backend_unsupported"
        );
        anyhow::ensure!(
            self.fixed_program_origin_allowed(&session.session_id).await,
            "shell.origin_denied"
        );
        Ok(())
    }

    /// Serves `native.shell.poll`: one bounded wait over a handle owned by the
    /// calling session. Passing `handle_ids` waits on up to four handles and
    /// returns as soon as any one reaches a terminal state.
    pub(crate) async fn execute_shell_poll(
        &self,
        session: &SessionRecord,
        input_json: &str,
    ) -> Result<ToolExecutionResult> {
        self.ensure_shell_async_control_allowed(session).await?;
        let input: ShellPollInput =
            serde_json::from_str(input_json).map_err(|_| anyhow!("shell.input_invalid"))?;
        let (handles, is_batch) = resolve_poll_handles(&input)?;
        let wait_secs = input.wait_secs.unwrap_or(DEFAULT_SHELL_POLL_WAIT_SECS);
        anyhow::ensure!(wait_secs <= MAX_SHELL_POLL_WAIT_SECS, "shell.input_invalid");
        let workspace_id = session.workspace_id.clone();
        let session_id = session.session_id.0.to_string();
        let payload = if is_batch {
            let snapshot = self
                .deps
                .shell_async_manager
                .poll_batch(&workspace_id, &session_id, &handles, wait_secs)
                .await?;
            batch_poll_payload(snapshot)
        } else {
            let polled = self
                .deps
                .shell_async_manager
                .poll_handle(&workspace_id, &session_id, &handles[0], wait_secs)
                .await?;
            single_poll_payload(polled)
        };
        Ok(ToolExecutionResult::succeeded(payload.to_string()))
    }

    /// Serves `native.shell.cancel`: idempotent graceful interrupt of a handle
    /// owned by the calling session, waiting (bounded) for the terminal state.
    /// The terminal tombstone is retained for later `poll` calls.
    pub(crate) async fn execute_shell_cancel(
        &self,
        session: &SessionRecord,
        input_json: &str,
        wait_cancel: Option<&tokio_util::sync::CancellationToken>,
    ) -> Result<ToolExecutionResult> {
        self.ensure_shell_async_control_allowed(session).await?;
        let input: ShellCancelInput =
            serde_json::from_str(input_json).map_err(|_| anyhow!("shell.input_invalid"))?;
        validate_shell_handle_id(&input.handle_id)?;
        let wait_secs = input.wait_secs.unwrap_or(DEFAULT_SHELL_CANCEL_WAIT_SECS);
        anyhow::ensure!(
            wait_secs <= MAX_SHELL_CANCEL_WAIT_SECS,
            "shell.input_invalid"
        );
        let workspace_id = session.workspace_id.clone();
        let session_id = session.session_id.0.to_string();
        let outcome = self
            .deps
            .shell_async_manager
            .cancel_handle_with_wait_cancel(
                &workspace_id,
                &session_id,
                &input.handle_id,
                wait_secs,
                wait_cancel,
            )
            .await?;
        Ok(ToolExecutionResult::succeeded(
            cancel_payload(&input.handle_id, outcome).to_string(),
        ))
    }
}
