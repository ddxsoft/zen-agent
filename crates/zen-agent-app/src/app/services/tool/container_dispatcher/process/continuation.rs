//! Admission checks and routing for approved one-shot continuations.
use super::*;

use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex as StdMutex};

use futures::FutureExt;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    BackendKind, ProgramOutputStream, RiskClass, RuntimeEventKind, ShellRunFinishedPayload,
    ShellRunProgressPayload, ShellRunStartedPayload,
};
use zen_agent_ports::ProgramOutputArtifactPort;

use crate::app::contracts::RuntimeEventJournal;
use crate::app::shell_async_manager::{
    ShellAsyncRunManager, ShellHandleAbandonGuard, ShellHandleRuntime, ShellProgressLine,
    ShellRunSpec, ShellRunTerminal, ShellWakeupNotice, MAX_SHELL_PROGRESS_TAIL_LINES,
};
use crate::app::shell_output_offload::{offload_shell_result, ShellOffloadContext};
use crate::sandbox_execution::REASON_CANCELLED;

/// Bounded progress queue for shell continuations. Lines are forwarded to
/// `shell.run.progress` runtime events and the promoted handle ring buffer, and
/// dropped instead of stalling the child's readers when the journal is slow.
const SHELL_CONTINUATION_PROGRESS_CHANNEL_CAPACITY: usize = 64;
/// Upper bound on draining the progress forwarder after the child exited.
const SHELL_PROGRESS_FORWARD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// Maximum `command_preview` byte length recorded in shell runtime events.
const SHELL_COMMAND_PREVIEW_MAX_BYTES: usize = 200;

pub(crate) fn shell_readonly_family_from_tool_name(tool_name: &str) -> Option<&str> {
    let family = tool_name
        .strip_prefix("native.shell.run:")?
        .strip_suffix(":read")?;
    (!family.is_empty()
        && family.len() <= 48
        && family
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'))
    .then_some(family)
}

pub(crate) fn shell_readonly_continuation_binding_ok(
    tool_spec_name: &str,
    plan_tool_name: &str,
) -> bool {
    tool_spec_name == "native.shell.run"
        && shell_readonly_family_from_tool_name(plan_tool_name).is_some()
}

pub(crate) fn shell_continuation_admission_ok(
    tool_spec_name: &str,
    plan_tool_name: &str,
    operation: ProcessOperationKind,
    backend: zen_agent_domain::BackendKind,
) -> bool {
    let backend_allowed = if operation == ProcessOperationKind::ShellReadOnly {
        matches!(
            backend,
            zen_agent_domain::BackendKind::LinuxNative
                | zen_agent_domain::BackendKind::WindowsNative
        )
    } else {
        backend == zen_agent_domain::BackendKind::Docker
            || (matches!(
                backend,
                zen_agent_domain::BackendKind::LinuxNative
                    | zen_agent_domain::BackendKind::WindowsNative
            ) && matches!(
                operation,
                ProcessOperationKind::OpaqueShell | ProcessOperationKind::FixedProgram
            ))
    };
    let tool_name_ok = if operation == ProcessOperationKind::FixedProgram {
        tool_spec_name == crate::app::fixed_program_admission::FIXED_PROGRAM_TOOL_NAME
            && plan_tool_name.starts_with("native.program.run:")
            && (plan_tool_name.ends_with(":read") || plan_tool_name.ends_with(":write"))
    } else if operation == ProcessOperationKind::ShellReadOnly {
        shell_readonly_continuation_binding_ok(tool_spec_name, plan_tool_name)
    } else {
        plan_tool_name == tool_spec_name
    };
    backend_allowed && tool_name_ok
}

fn attach_shell_readonly_result_family(result_json: &str, tool_name: &str) -> Result<String> {
    let Some(family) = shell_readonly_family_from_tool_name(tool_name) else {
        return Ok(result_json.to_owned());
    };
    let mut value: serde_json::Value = serde_json::from_str(result_json)?;
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "execpolicy_family".to_owned(),
            serde_json::Value::String(family.to_owned()),
        );
    }
    Ok(value.to_string())
}

impl ToolService {
    pub(crate) async fn execute_scoped_process_continuation(
        &self,
        tool_spec: &ToolSpec,
        continuation: PreparedSandboxContinuation,
        turn_context: Option<&TurnExecutionContext>,
        audit_session: Option<(&zen_agent_domain::SessionId, &mut i64)>,
    ) -> Result<(
        ToolExecutionResult,
        Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
    )> {
        use zen_agent_domain::{ExecutionMode, LeaseNonce, LeaseOwnerToken};

        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?;
        let handoff = self
            .deps
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow!("approval.execution_admission_denied"))?;
        let plan = continuation.plan();
        let plan_operation = plan.process().operation;
        if !shell_continuation_admission_ok(
            &tool_spec.name,
            plan.tool_name(),
            plan_operation,
            plan.backend(),
        ) {
            return Err(anyhow!("approval.execution_admission_denied"));
        }
        let reusable_coverage = continuation.reusable_coverage().cloned();
        if plan.process().operation == ProcessOperationKind::ConstrainedSnapshotTest {
            self.deps
                .constrained_process_descriptor
                .as_ref()
                .ok_or_else(|| anyhow!("approval.execution_admission_denied"))?
                .revalidate_plan(plan)?;
        }
        let stdio_config = if plan.process().operation == ProcessOperationKind::McpStdioServer {
            let context = trusted_mcp_process_session_context(
                plan.tool_name(),
                plan.workspace_id(),
                plan.session_id(),
            )?;
            let (config, trust) = self
                .stdio_config(plan.workspace_id(), &context.server_id)
                .await?;
            let session_id = zen_agent_domain::SessionId(Uuid::parse_str(plan.session_id())?);
            let session = self
                .deps
                .sessions
                .get_session(&session_id)
                .await?
                .ok_or_else(|| anyhow!("session.not_found"))?;
            if session.workspace_id != plan.workspace_id() {
                return Err(anyhow!("approval.execution_admission_denied"));
            }
            let current = crate::app::mcp_stdio_admission::descriptor(
                &config,
                &trust,
                &session.authorization_root,
            )?;
            if &current.digest != plan.tool_descriptor_digest() {
                return Err(anyhow!("mcp.stdio.binding_stale"));
            }
            Some(config)
        } else {
            None
        };
        let expected_breaker_epoch = handoff.current_breaker_epoch().await?;
        let request = crate::sandbox_execution::CoordinateExecutionRequest {
            trusted_actor: turn_context.and_then(TurnExecutionContext::actor).cloned(),
            authority: continuation.authority().clone(),
            plan: plan.as_ref().clone(),
            exec: continuation.exec().clone(),
            expected_grant_scope_digest: reusable_coverage
                .as_ref()
                .map(|coverage| coverage.presented_grant_scope_digest.clone()),
            reusable_coverage,
            lease_nonce: LeaseNonce::parse(Uuid::new_v4().simple().to_string())?,
            owner_token: LeaseOwnerToken::parse(Uuid::new_v4().simple().to_string())?,
            expected_breaker_epoch,
            ttl_policy: handoff.ttl_policy().clone(),
            cancellation: turn_context
                .map(TurnExecutionContext::cancellation_token)
                .unwrap_or_default(),
        };
        match (plan.process().operation, plan.process().mode) {
            (
                ProcessOperationKind::OpaqueShell | ProcessOperationKind::ShellReadOnly,
                ExecutionMode::OneShot,
            ) => {
                // v0.31.2: owned shell execution shared by the synchronous path
                // and the promoted background handle. `Box::pin` keeps this
                // future stack-friendly; the live breaker epoch was already
                // loaded above in `execute_scoped_process_continuation`.
                Box::pin(self.execute_shell_one_shot_continuation(
                    bridge.clone(),
                    &continuation,
                    request,
                    turn_context,
                    audit_session,
                ))
                .await
            }
            (ProcessOperationKind::FixedProgram, ExecutionMode::OneShot) => {
                Box::pin(self.execute_fixed_program_continuation(
                    bridge.clone(),
                    &continuation,
                    request,
                    audit_session,
                ))
                .await
            }
            (
                ProcessOperationKind::LocalSkillExecutable
                | ProcessOperationKind::LocalPluginExecutable,
                ExecutionMode::OneShot,
            ) => {
                let coordinated = bridge
                    .execute_extension_one_shot(request)
                    .await
                    .map_err(anyhow::Error::from)?;
                Ok((
                    ToolExecutionResult::succeeded(
                        serde_json::json!({
                            "contract_kind": "sandboxed_local_executable_output",
                            "exit_code": coordinated.output.exit_code(),
                            "stdout": String::from_utf8_lossy(coordinated.output.stdout()),
                            "stderr": String::from_utf8_lossy(coordinated.output.stderr()),
                            "truncated": coordinated.output.truncated(),
                        })
                        .to_string(),
                    ),
                    None,
                ))
            }
            (ProcessOperationKind::ConstrainedSnapshotTest, ExecutionMode::OneShot) => {
                let coordinated = bridge
                    .execute_constrained_one_shot(request)
                    .await
                    .map_err(anyhow::Error::from)?;
                Ok((
                    ToolExecutionResult::succeeded(
                        serde_json::json!({
                            "contract_kind": "constrained_snapshot_test_output",
                            "exit_code": coordinated.output.exit_code(),
                            "stdout": String::from_utf8_lossy(coordinated.output.stdout()),
                            "stderr": String::from_utf8_lossy(coordinated.output.stderr()),
                            "truncated": coordinated.output.truncated(),
                        })
                        .to_string(),
                    ),
                    coordinated.output_candidate,
                ))
            }
            (ProcessOperationKind::McpStdioServer, ExecutionMode::ProcessSession) => {
                let context = trusted_mcp_process_session_context(
                    plan.tool_name(),
                    plan.workspace_id(),
                    plan.session_id(),
                )?;
                let binding = bridge
                    .start_mcp_stdio_session(context.clone(), request)
                    .await
                    .map_err(anyhow::Error::from)?;
                let active_grants = if let Some(store) = self.deps.mcp_tool_grants.as_deref() {
                    let stdio_config = stdio_config.as_ref().unwrap();
                    let server_id =
                        zen_agent_domain::McpServerId::new(stdio_config.server_id.clone())?;
                    store.list_mcp_tool_grants_for_server(&server_id).await?
                } else {
                    Vec::new()
                };
                let _conflicts = bridge
                    .initialize_mcp_stdio_session(
                        &context,
                        &binding,
                        stdio_config.as_ref().unwrap(),
                        &active_grants,
                    )
                    .await?;
                if let Some(registry) = self.deps.mcp_catalog_registry.as_ref() {
                    if let Some(raw_tools) =
                        bridge.mcp_stdio_raw_catalog(&context, &binding).await?
                    {
                        if let Err(error) = registry
                            .record_approved_stdio_catalog_snapshot(
                                stdio_config.as_ref().unwrap(),
                                raw_tools,
                            )
                            .await
                        {
                            tracing::warn!(
                                server_id = %context.server_id,
                                error = %error,
                                "failed to persist approved stdio MCP catalog snapshot"
                            );
                        }
                    }
                }
                Ok((
                    ToolExecutionResult::succeeded(
                        serde_json::json!({
                            "contract_kind": "mcp_stdio_connection_ready",
                            "lease_expires_at": binding.lease_expires_at
                                .format(&time::format_description::well_known::Rfc3339)
                                .ok(),
                        })
                        .to_string(),
                    ),
                    None,
                ))
            }
            _ => Err(anyhow!("approval.execution_admission_denied")),
        }
    }

    /// One approved shell continuation: synchronous by default, or a managed
    /// async-capable run that is promoted to a `shell_async_handle/v1` handle
    /// when it exceeds `wait_secs`.
    ///
    /// The same owned [`ShellRunExecution`] serves both paths, so runtime
    /// events, dual-stream progress, redacted offload, terminal classification
    /// (`interrupted`/`timed_out` from the coordinator result), and wakeup
    /// notices cannot drift between synchronous, inline-async, and promoted
    /// runs.
    async fn execute_shell_one_shot_continuation(
        &self,
        bridge: Arc<crate::app::sandbox_process_bridge::SandboxProcessBridge>,
        continuation: &PreparedSandboxContinuation,
        mut request: crate::sandbox_execution::CoordinateExecutionRequest,
        turn_context: Option<&TurnExecutionContext>,
        mut audit_session: Option<(&zen_agent_domain::SessionId, &mut i64)>,
    ) -> Result<(
        ToolExecutionResult,
        Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
    )> {
        let plan = continuation.plan();
        let input_json = continuation.input_json();
        // `input_json` is only trusted for the redacted command preview (and the
        // already-validated optional `wait_secs`); every execution fact below is
        // derived from the approved immutable plan so it cannot drift from what
        // admission approved.
        let wait_secs =
            crate::app::opaque_shell_admission::shell_async_execution_options(input_json)?
                .wait_secs;
        let backend = plan.backend();
        let native_backend = matches!(
            backend,
            BackendKind::LinuxNative | BackendKind::WindowsNative
        );
        let timeout_secs = plan.resources().wall_clock_ms().div_ceil(1_000);
        let async_capable = native_backend
            && wait_secs.is_some_and(|wait| wait < timeout_secs);
        let execution_id = plan.execution_id().to_string();
        let workspace_id = plan.workspace_id().to_owned();
        let session_id_str = plan.session_id().to_owned();
        let session_id = zen_agent_domain::SessionId(Uuid::parse_str(&session_id_str)?);
        let handle_id = async_capable
            .then(|| ShellAsyncRunManager::handle_id_for_execution(&execution_id));
        let cwd_relative =
            crate::app::sandbox_process_bridge::shell_relative_working_directory(plan);
        let command_preview = shell_command_preview(input_json);
        let is_shell_readonly =
            plan.process().operation == ProcessOperationKind::ShellReadOnly;
        let classification = if is_shell_readonly {
            "read"
        } else if plan.risk().classes().contains(&RiskClass::WorkspaceWrite) {
            "write"
        } else {
            "opaque"
        };
        let sandbox_working_directory = if backend == BackendKind::Docker {
            if cwd_relative == "." {
                "/workspace".to_owned()
            } else {
                format!("/workspace/{cwd_relative}")
            }
        } else {
            plan.working_directory().display_path().to_owned()
        };
        let tool_name = plan.tool_name().to_owned();
        let manager = self.deps.shell_async_manager.clone();
        let mut reservation = if async_capable {
            Some(manager.try_reserve_slot(&workspace_id, &session_id_str)?)
        } else {
            None
        };

        // The turn token only bounds what happens before a promotion; once
        // promoted, the background handle is governed by its own cancel token.
        // A turn that is already cancelled before dispatch still propagates as
        // a pre-spawn cancellation.
        let turn_token = turn_context.map(TurnExecutionContext::cancellation_token);
        let run_token = if async_capable {
            let token = reservation
                .as_ref()
                .expect("async-capable shell run has a slot reservation")
                .cancel_token();
            if turn_token
                .as_ref()
                .is_some_and(|turn| turn.is_cancelled())
            {
                token.cancel();
            }
            request.cancellation = token.clone();
            Some(token)
        } else {
            None
        };

        let initial_cursor = audit_session.as_ref().map(|(_, cursor)| **cursor).unwrap_or(0);
        let mut writer =
            ShellEventWriter::new(self.deps.journal.clone(), session_id, initial_cursor);
        let started_payload = ShellRunStartedPayload {
            execution_id: execution_id.clone(),
            handle_id: handle_id.clone(),
            command_preview: command_preview.clone(),
            cwd_relative: cwd_relative.clone(),
            classification: classification.to_owned(),
            timeout_secs,
            promoted_async: async_capable,
        };
        writer
            .append_value(
                RuntimeEventKind::ShellRunStarted,
                serde_json::to_value(&started_payload)?,
            )
            .await;
        if let Some((_session, cursor)) = audit_session.as_mut() {
            **cursor = writer.cursor();
        }

        let started_at = std::time::Instant::now();
        let shared = Arc::new(ShellRunShared::new(handle_id.clone()));
        let observer_token = request.cancellation.clone();
        let execution = ShellRunExecution {
            bridge,
            request: Some(request),
            observer_token,
            observer_hub: self.deps.program_observer_hub.clone(),
            writer,
            shared: Arc::clone(&shared),
            shell_manager: Arc::clone(&manager),
            workspace_id: workspace_id.clone(),
            session_id: session_id_str.clone(),
            execution_id,
            async_handle_id: handle_id.clone(),
            command_preview: command_preview.clone(),
            cwd_relative: cwd_relative.clone(),
            result_context: ShellResultContext {
                backend,
                timeout_secs,
                sandbox_working_directory,
                cwd_relative: cwd_relative.clone(),
                tool_name,
                is_shell_readonly,
            },
            artifacts: self.deps.program_output_artifacts.clone(),
            started_at,
        };

        if !async_capable {
            let final_cursor = Box::pin(execution.run()).await;
            if let Some((_session, cursor)) = audit_session.as_mut() {
                **cursor = final_cursor;
            }
            let outcome = shared
                .take_outcome()
                .ok_or_else(|| anyhow!("shell.run.failed"))?;
            return inline_shell_result(outcome);
        }

        let run_token = run_token.expect("async-capable shell run has a dedicated token");
        let wait_secs = wait_secs.expect("async-capable shell run has wait_secs");
        let handle_id = handle_id.expect("async-capable shell run has a handle id");
        // Cancels the run token if this foreground future is dropped before it
        // promotes the run, so an aborted caller/task cannot orphan the child.
        let mut foreground_guard = ShellForegroundRunGuard::new(run_token.clone());
        // Supervisor isolates the background task: a panic (or any future abort)
        // must never leave a phantom `running` handle or leak the quota slot.
        let supervisor_shared = Arc::clone(&shared);
        let supervisor_execution_id = execution.execution_id.clone();
        let reservation_done_guard = reservation
            .as_ref()
            .map(|reserved| reserved.arm_completion_guard());
        let run_future = execution.run();
        let _run_task = tokio::spawn(async move {
            let _reservation_done_guard = reservation_done_guard;
            match AssertUnwindSafe(run_future).catch_unwind().await {
                Ok(_cursor) => {}
                Err(_panic) => {
                    tracing::warn!(
                        reason_code = "shell.async_task_panicked",
                        execution_id = %supervisor_execution_id,
                        "background shell task panicked without a terminal outcome"
                    );
                    supervisor_shared.abort_after_panic("shell.async_task_panicked");
                }
            }
        });

        let wait_outcome = if wait_secs == 0 {
            if run_token.is_cancelled() {
                ShellWaitOutcome::RunCancelled
            } else {
                ShellWaitOutcome::Elapsed
            }
        } else {
            let mut done_rx = shared.subscribe_done();
            let sleep = tokio::time::sleep(std::time::Duration::from_secs(wait_secs));
            match turn_token.as_ref() {
                Some(turn) => {
                    tokio::select! {
                        biased;
                        _ = turn.cancelled() => ShellWaitOutcome::TurnCancelled,
                        _ = run_token.cancelled() => ShellWaitOutcome::RunCancelled,
                        _ = sleep => ShellWaitOutcome::Elapsed,
                        _ = wait_for_shell_done(&mut done_rx) => ShellWaitOutcome::Done,
                    }
                }
                None => {
                    tokio::select! {
                        biased;
                        _ = run_token.cancelled() => ShellWaitOutcome::RunCancelled,
                        _ = sleep => ShellWaitOutcome::Elapsed,
                        _ = wait_for_shell_done(&mut done_rx) => ShellWaitOutcome::Done,
                    }
                }
            }
        };

        if matches!(wait_outcome, ShellWaitOutcome::TurnCancelled) {
            return settle_inline_after_cancel(&shared, &run_token, "turn.cancelled").await;
        }
        if matches!(wait_outcome, ShellWaitOutcome::RunCancelled) {
            return settle_inline_after_cancel(&shared, &run_token, "shell.async_drained").await;
        }

        let turn_cancelled = turn_token
            .as_ref()
            .is_some_and(|turn| turn.is_cancelled());
        let decision = {
            let mut state = shared.lock();
            if let Some(outcome) = state.outcome.clone() {
                ShellForegroundDecision::Inline(outcome)
            } else if let Some(reason) = state.task_ended_without_outcome.clone() {
                ShellForegroundDecision::TaskFailed(reason)
            } else if turn_cancelled {
                // Re-check the turn token while holding the arbitration lock:
                // an `interrupt_session` that landed after `wait_secs` elapsed
                // must not get a fresh background handle promoted.
                ShellForegroundDecision::TurnCancelled
            } else if state.inline_claimed {
                ShellForegroundDecision::WaitInline
            } else {
                match manager.register_handle(
                    reservation.take().expect("reserved shell slot"),
                    ShellRunSpec {
                        workspace_id: workspace_id.clone(),
                        session_id: session_id_str.clone(),
                        handle_id: handle_id.clone(),
                        command_preview: command_preview.clone(),
                        cwd_relative: cwd_relative.clone(),
                        started_at,
                        timeout: Some(std::time::Duration::from_secs(timeout_secs)),
                    },
                ) {
                    Ok(runtime) => {
                        for line in state.progress.iter() {
                            runtime.record_progress(&line.stream, line.elapsed_ms, &line.line);
                        }
                        let progress_tail: Vec<ShellProgressLine> =
                            state.progress.iter().cloned().collect();
                        state.promotion = Some(runtime.clone());
                        state.abandon_guard = Some(runtime.abandon_guard());
                        ShellForegroundDecision::Promoted {
                            runtime,
                            progress_tail,
                        }
                    }
                    Err(error) => ShellForegroundDecision::RegisterFailed(error),
                }
            }
        };

        match decision {
            ShellForegroundDecision::Inline(outcome) => inline_shell_result(outcome),
            ShellForegroundDecision::TaskFailed(reason) => Err(anyhow!(reason)),
            ShellForegroundDecision::TurnCancelled => {
                settle_inline_after_cancel(&shared, &run_token, "turn.cancelled").await
            }
            ShellForegroundDecision::WaitInline => {
                let mut done_rx = shared.subscribe_done();
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(30),
                    wait_for_shell_done(&mut done_rx),
                )
                .await;
                match shared.take_outcome() {
                    Some(outcome) => inline_shell_result(outcome),
                    None => Err(anyhow!(shared
                        .failure_reason()
                        .unwrap_or_else(|| "shell.run.failed".to_owned()))),
                }
            }
            ShellForegroundDecision::RegisterFailed(error) => {
                // Registration was rejected (shutdown/drain/limit); stop the
                // in-flight run instead of leaving an untracked child.
                run_token.cancel();
                let mut done_rx = shared.subscribe_done();
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(30),
                    wait_for_shell_done(&mut done_rx),
                )
                .await;
                match shared.take_outcome() {
                    Some(outcome) => inline_shell_result(outcome),
                    None => Err(error),
                }
            }
            ShellForegroundDecision::Promoted {
                runtime: _runtime,
                progress_tail,
            } => {
                // The promoted background handle already shares `run_token` as
                // its cancel token; dropping this foreground is no longer a
                // cancellation signal.
                foreground_guard.disarm();
                let elapsed_ms = elapsed_since(started_at);
                let payload = serde_json::json!({
                    "contract_kind": "shell_async_handle/v1",
                    "status": "running",
                    "handle_id": handle_id,
                    "command_preview": command_preview,
                    "cwd_relative": cwd_relative,
                    "timeout_secs": timeout_secs,
                    "wait_secs": wait_secs,
                    "elapsed_ms": elapsed_ms,
                    "progress_tail": progress_tail,
                    "content_trust": "untrusted_external_tool_output",
                });
                Ok((ToolExecutionResult::succeeded(payload.to_string()), None))
            }
        }
    }
}

enum ShellWaitOutcome {
    Done,
    Elapsed,
    TurnCancelled,
    RunCancelled,
}

/// Drop guard for the foreground `wait_secs` waiter: cancels the run token if
/// the waiter future is dropped before promotion.
struct ShellForegroundRunGuard {
    token: CancellationToken,
    armed: bool,
}

impl ShellForegroundRunGuard {
    fn new(token: CancellationToken) -> Self {
        Self { token, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ShellForegroundRunGuard {
    fn drop(&mut self) {
        if self.armed {
            self.token.cancel();
        }
    }
}

enum ShellForegroundDecision {
    Inline(Result<String, String>),
    WaitInline,
    TaskFailed(String),
    TurnCancelled,
    RegisterFailed(anyhow::Error),
    Promoted {
        runtime: ShellHandleRuntime,
        progress_tail: Vec<ShellProgressLine>,
    },
}

/// Cancels the run and waits (bounded) for its inline terminal outcome so a
/// cancelled turn never promotes a background handle.
async fn settle_inline_after_cancel(
    shared: &ShellRunShared,
    run_token: &CancellationToken,
    fallback_reason: &str,
) -> Result<(
    ToolExecutionResult,
    Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
)> {
    run_token.cancel();
    let mut done_rx = shared.subscribe_done();
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        wait_for_shell_done(&mut done_rx),
    )
    .await;
    match shared.take_outcome() {
        Some(outcome) => inline_shell_result(outcome),
        None => Err(anyhow!(
            shared
                .failure_reason()
                .unwrap_or_else(|| fallback_reason.to_owned())
        )),
    }
}

struct ShellRunOutcome {
    result: Result<String, String>,
    terminal: ShellRunTerminal,
    status: String,
    exit_code: Option<i32>,
    artifact_id: Option<String>,
    stdout_bytes: u64,
    stderr_bytes: u64,
    truncated: bool,
}

struct ShellResultContext {
    backend: BackendKind,
    timeout_secs: u64,
    sandbox_working_directory: String,
    cwd_relative: String,
    tool_name: String,
    is_shell_readonly: bool,
}

impl ShellResultContext {
    fn base_result_json(
        &self,
        output: &zen_agent_domain::SandboxExecResult,
        elapsed_ms: u64,
    ) -> serde_json::Value {
        let is_docker = self.backend == BackendKind::Docker;
        serde_json::json!({
            "exit_code": output.exit_code(),
            "stdout": String::from_utf8_lossy(output.stdout()),
            "stderr": String::from_utf8_lossy(output.stderr()),
            "stdout_truncated": output.truncated(),
            "stderr_truncated": output.truncated(),
            "redacted_env_count": 0,
            "timed_out": output.timed_out(),
            "interrupted": output.interrupted(),
            "timeout_secs": self.timeout_secs,
            "elapsed_ms": elapsed_ms,
            "kill_status": "not_needed",
            "shell_host": self.backend.as_str(),
            "shell_classification": if is_docker {
                "sandboxed_opaque"
            } else {
                "local_supervised_native"
            },
            "shell_reason_code": if is_docker {
                "sandbox.opaque_shell"
            } else {
                "sandbox.local_supervised_native"
            },
            "sandbox_working_directory": self.sandbox_working_directory,
            "cwd_relative": self.cwd_relative,
            "workspace_view": if is_docker {
                "isolated_snapshot"
            } else {
                "local_workspace"
            },
            "host_absolute_paths_available": !is_docker,
            "workspace_path_hint": if is_docker {
                "Use relative paths under /workspace. Large workspaces contain only the explicitly declared workspace_files; host absolute paths are not mounted."
            } else {
                "Commands execute locally under the current host user inside the authorized workspace directory with scrubbed environment, process-group/job containment, and wall-clock limits (without container filesystem or network namespace isolation)."
            },
        })
    }
}

/// One independent runtime-event writer cursor. The background execution owns
/// its own writer so it never borrows the foreground turn's `&mut i64` cursor;
/// the SQLite store allocates `MAX(sequence_no) + 1` and reallocates stale
/// cursors, so concurrent foreground and background appends stay ordered.
struct ShellEventWriter {
    journal: Arc<dyn RuntimeEventJournal>,
    session_id: zen_agent_domain::SessionId,
    next_sequence_no: i64,
}

impl ShellEventWriter {
    fn new(
        journal: Arc<dyn RuntimeEventJournal>,
        session_id: zen_agent_domain::SessionId,
        next_sequence_no: i64,
    ) -> Self {
        Self {
            journal,
            session_id,
            next_sequence_no,
        }
    }

    fn cursor(&self) -> i64 {
        self.next_sequence_no
    }

    async fn append_value(&mut self, kind: RuntimeEventKind, payload: serde_json::Value) -> bool {
        let event_kind = kind.as_str();
        match self
            .journal
            .append(
                &self.session_id,
                &mut self.next_sequence_no,
                kind,
                payload.to_string(),
            )
            .await
        {
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(
                    event_kind,
                    error = %error,
                    "shell run runtime event append failed"
                );
                false
            }
        }
    }
}

#[derive(Default)]
struct ShellRunSharedState {
    promotion: Option<ShellHandleRuntime>,
    abandon_guard: Option<ShellHandleAbandonGuard>,
    inline_claimed: bool,
    finished: bool,
    outcome: Option<Result<String, String>>,
    /// Set by the task supervisor when the execution future panicked (or ended
    /// without publishing an outcome): the foreground must fail promptly instead
    /// of promoting a dead run.
    task_ended_without_outcome: Option<String>,
    progress: VecDeque<ShellProgressLine>,
}

/// Shared arbitration state between the foreground `wait_secs` waiter and the
/// owned shell execution. Exactly one of `inline_claimed` (foreground returns
/// the result) or `promotion` (foreground registered a background handle) can
/// win, so a result finishing at the `wait_secs` boundary is never lost and the
/// quota reservation is consumed at most once.
struct ShellRunShared {
    state: StdMutex<ShellRunSharedState>,
    done_tx: tokio::sync::watch::Sender<bool>,
    /// Precomputed `sh_<execution_id>` for async-capable runs; `None` for pure
    /// synchronous runs that never expose a handle.
    handle_id: Option<String>,
}

impl ShellRunShared {
    fn new(handle_id: Option<String>) -> Self {
        let (done_tx, _done_rx) = tokio::sync::watch::channel(false);
        Self {
            state: StdMutex::new(ShellRunSharedState::default()),
            done_tx,
            handle_id,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ShellRunSharedState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn subscribe_done(&self) -> tokio::sync::watch::Receiver<bool> {
        self.done_tx.subscribe()
    }

    fn record_progress(&self, stream: &str, elapsed_ms: u64, line: &str) {
        let mut state = self.lock();
        state.progress.push_back(ShellProgressLine {
            stream: stream.to_owned(),
            elapsed_ms,
            line: line.to_owned(),
        });
        while state.progress.len() > MAX_SHELL_PROGRESS_TAIL_LINES {
            state.progress.pop_front();
        }
        if let Some(runtime) = state.promotion.as_ref() {
            runtime.record_progress(stream, elapsed_ms, line);
        }
    }

    /// Deterministic handle identity for async-capable runs, known before the
    /// handle is registered so early `shell.run.progress` events already carry
    /// the same `sh_<execution_id>` as `shell.run.started`/`shell.run.finished`.
    fn current_handle_id(&self) -> Option<String> {
        self.handle_id.clone()
    }

    fn take_outcome(&self) -> Option<Result<String, String>> {
        self.lock().outcome.take()
    }

    fn failure_reason(&self) -> Option<String> {
        self.lock().task_ended_without_outcome.clone()
    }

    /// Task supervisor failure path: the spawned execution future panicked (or
    /// otherwise ended) without publishing an outcome. The abandon guard is
    /// taken and dropped by the supervisor task so the handle is marked
    /// abandoned regardless of other `Arc` holders, and the foreground waiter is
    /// woken immediately.
    fn abort_after_panic(&self, reason: &str) {
        let guard = {
            let mut state = self.lock();
            state.task_ended_without_outcome = Some(reason.to_owned());
            state.finished = true;
            state.abandon_guard.take()
        };
        // Dropping the guard marks the registered handle abandoned and signals
        // its watchers; it is a no-op if the handle already completed.
        drop(guard);
        let _ = self.done_tx.send(true);
    }
}

async fn wait_for_shell_done(rx: &mut tokio::sync::watch::Receiver<bool>) {
    loop {
        let done = *rx.borrow();
        if done {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn shell_progress_forwarder(
    mut progress_rx: tokio::sync::mpsc::Receiver<zen_agent_adapters::ProgramProgressEvent>,
    mut writer: ShellEventWriter,
    execution_id: String,
    shared: Arc<ShellRunShared>,
) {
    while let Some(event) = progress_rx.recv().await {
        let stream: ProgramOutputStream = event.stream();
        let elapsed_ms = event.elapsed_ms();
        let line = event.line_redacted().to_owned();
        shared.record_progress(stream.as_str(), elapsed_ms, &line);
        let payload = ShellRunProgressPayload {
            execution_id: execution_id.clone(),
            handle_id: shared.current_handle_id(),
            stream,
            elapsed_ms,
            line,
        };
        writer
            .append_value(
                RuntimeEventKind::ShellRunProgress,
                serde_json::to_value(payload).unwrap_or(serde_json::Value::Null),
            )
            .await;
    }
}

fn shell_command_preview(input_json: &str) -> String {
    let command = serde_json::from_str::<serde_json::Value>(input_json)
        .ok()
        .and_then(|value| {
            value
                .get("command")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let redacted = zen_agent_domain::redact_credential_text(&command);
    truncate_utf8(&redacted, SHELL_COMMAND_PREVIEW_MAX_BYTES)
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn elapsed_since(started_at: std::time::Instant) -> u64 {
    started_at.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn inline_shell_result(
    outcome: Result<String, String>,
) -> Result<(
    ToolExecutionResult,
    Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
)> {
    match outcome {
        Ok(json) => Ok((ToolExecutionResult::succeeded(json), None)),
        Err(message) => Err(anyhow::Error::msg(message)),
    }
}

/// Owned one-shot shell execution shared by the synchronous path and the
/// promoted background handle. It writes `shell.run.started` / progress /
/// finished events, forwards dual-stream redacted progress into both the
/// promotion ring and the registered handle, consumes the adapter's
/// authoritative `interrupted()` / `timed_out()`, and handles `Ok(output)` and
/// `Err(CoordinatorError)` terminal states without ever leaking an `abandoned`
/// handle for a pre-spawn cancellation.
struct ShellRunExecution {
    bridge: Arc<crate::app::sandbox_process_bridge::SandboxProcessBridge>,
    request: Option<crate::sandbox_execution::CoordinateExecutionRequest>,
    observer_token: CancellationToken,
    observer_hub: Arc<zen_agent_adapters::ProgramExecutionObserverHub>,
    writer: ShellEventWriter,
    shared: Arc<ShellRunShared>,
    shell_manager: Arc<ShellAsyncRunManager>,
    workspace_id: String,
    session_id: String,
    execution_id: String,
    /// Async-capable handle identity (`sh_...`) echoed by `shell.run.finished`
    /// regardless of whether the run was actually promoted.
    async_handle_id: Option<String>,
    command_preview: String,
    cwd_relative: String,
    result_context: ShellResultContext,
    artifacts: Option<Arc<dyn ProgramOutputArtifactPort>>,
    started_at: std::time::Instant,
}

impl ShellRunExecution {
    async fn run(mut self) -> i64 {
        #[cfg(test)]
        self.run_test_hook().await;
        let request = self
            .request
            .take()
            .expect("shell execution request consumed once");
        let (progress_tx, progress_rx) =
            tokio::sync::mpsc::channel::<zen_agent_adapters::ProgramProgressEvent>(
                SHELL_CONTINUATION_PROGRESS_CHANNEL_CAPACITY,
            );
        let observer_guard = self.observer_hub.register(
            self.execution_id.clone(),
            self.observer_token.clone(),
            progress_tx,
        );
        let forwarder_writer = ShellEventWriter::new(
            self.writer.journal.clone(),
            self.writer.session_id.clone(),
            0,
        );
        let mut forwarder = tokio::spawn(shell_progress_forwarder(
            progress_rx,
            forwarder_writer,
            self.execution_id.clone(),
            Arc::clone(&self.shared),
        ));

        let raw_result = self.bridge.execute_shell_one_shot_raw(request).await;
        let elapsed_ms = elapsed_since(self.started_at);

        drop(observer_guard);
        if tokio::time::timeout(SHELL_PROGRESS_FORWARD_TIMEOUT, &mut forwarder)
            .await
            .is_err()
        {
            forwarder.abort();
        }

        let outcome = self.finalize_outcome(raw_result, elapsed_ms).await;
        self.publish_outcome(outcome, elapsed_ms).await;
        self.writer.cursor()
    }

    async fn finalize_outcome(
        &self,
        raw_result: std::result::Result<
            crate::sandbox_execution::CoordinatedOneShotResult,
            crate::sandbox_execution::CoordinatorError,
        >,
        elapsed_ms: u64,
    ) -> ShellRunOutcome {
        match raw_result {
            Ok(coordinated) => {
                let output = coordinated.output;
                let exit_code = output.exit_code();
                let interrupted = output.interrupted();
                let timed_out = output.timed_out();
                let truncated = output.truncated();
                let status = if interrupted {
                    "interrupted"
                } else if timed_out {
                    "timed_out"
                } else if exit_code == 0 {
                    "completed"
                } else {
                    "failed"
                };
                let stdout_bytes = output.stdout().len() as u64;
                let stderr_bytes = output.stderr().len() as u64;
                let base = self.result_context.base_result_json(&output, elapsed_ms);
                let enriched = if self.result_context.is_shell_readonly {
                    attach_shell_readonly_result_family(
                        &base.to_string(),
                        &self.result_context.tool_name,
                    )
                } else {
                    Ok(base.to_string())
                };
                let projected = match enriched {
                    Ok(enriched_json) => {
                        offload_shell_result(
                            &enriched_json,
                            ShellOffloadContext {
                                artifacts: self.artifacts.as_deref(),
                                workspace_id: &self.workspace_id,
                                session_id: &self.session_id,
                                execution_id: &self.execution_id,
                            },
                        )
                        .await
                    }
                    Err(error) => Err(error),
                };
                match projected {
                    Ok(final_json) => {
                        let parsed: serde_json::Value =
                            serde_json::from_str(&final_json).unwrap_or(serde_json::Value::Null);
                        let preview_stdout = parsed
                            .get("stdout")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let preview_stderr = parsed
                            .get("stderr")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let output_artifacts: Option<zen_agent_domain::ProgramOutputArtifacts> =
                            parsed
                                .get("output_artifacts")
                                .cloned()
                                .and_then(|value| serde_json::from_value(value).ok());
                        let output_artifacts_unavailable = parsed
                            .get("output_artifacts_unavailable")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        let execpolicy_family = parsed
                            .get("execpolicy_family")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned);
                        let artifact_id = output_artifacts
                            .as_ref()
                            .map(|artifacts| artifacts.artifact_id.clone())
                            .or_else(|| {
                                parsed
                                    .pointer("/output_artifacts/artifact_id")
                                    .and_then(serde_json::Value::as_str)
                                    .map(str::to_owned)
                            });
                        ShellRunOutcome {
                            result: Ok(final_json),
                            terminal: ShellRunTerminal {
                                status: status.to_owned(),
                                exit_code: Some(exit_code),
                                elapsed_ms,
                                stdout: preview_stdout,
                                stderr: preview_stderr,
                                artifact_id: artifact_id.clone(),
                                output_artifacts,
                                output_artifacts_unavailable,
                                execpolicy_family,
                                error: None,
                            },
                            status: status.to_owned(),
                            exit_code: Some(exit_code),
                            artifact_id,
                            stdout_bytes,
                            stderr_bytes,
                            truncated,
                        }
                    }
                    Err(error) => {
                        tracing::warn!(
                            execution_id = %self.execution_id,
                            error = %error,
                            "shell output projection failed"
                        );
                        ShellRunOutcome {
                            result: Err("shell.offload_failed".to_owned()),
                            terminal: ShellRunTerminal {
                                status: "failed".to_owned(),
                                exit_code: Some(exit_code),
                                elapsed_ms,
                                stdout: String::new(),
                                stderr: String::new(),
                                artifact_id: None,
                                output_artifacts: None,
                                output_artifacts_unavailable: false,
                                execpolicy_family: None,
                                error: Some("shell.offload_failed".to_owned()),
                            },
                            status: "failed".to_owned(),
                            exit_code: Some(exit_code),
                            artifact_id: None,
                            stdout_bytes,
                            stderr_bytes,
                            truncated,
                        }
                    }
                }
            }
            Err(error) => {
                let reason = error.reason_code();
                let status = if reason == REASON_CANCELLED {
                    "interrupted"
                } else {
                    "failed"
                };
                let error_code = (status != "interrupted").then(|| reason.to_owned());
                ShellRunOutcome {
                    result: Err(reason.to_owned()),
                    terminal: ShellRunTerminal {
                        status: status.to_owned(),
                        exit_code: None,
                        elapsed_ms,
                        stdout: String::new(),
                        stderr: String::new(),
                        artifact_id: None,
                        output_artifacts: None,
                        output_artifacts_unavailable: false,
                        execpolicy_family: None,
                        error: error_code,
                    },
                    status: status.to_owned(),
                    exit_code: None,
                    artifact_id: None,
                    stdout_bytes: 0,
                    stderr_bytes: 0,
                    truncated: false,
                }
            }
        }
    }

    async fn publish_outcome(&mut self, outcome: ShellRunOutcome, elapsed_ms: u64) {
        let promoted_runtime = {
            let mut state = self.shared.lock();
            if state.promotion.is_some() {
                state.promotion.clone()
            } else {
                state.inline_claimed = true;
                None
            }
        };
        match promoted_runtime {
            Some(runtime) => {
                let handle_id = runtime.handle_id().to_owned();
                // Atomic presence + drain check under the manager state lock
                // BEFORE emitting `ShellRunFinished`, so `wakeup_disposition`
                // matches whether a `notify_only` notice was actually enqueued.
                let notice = ShellWakeupNotice {
                    handle_id: handle_id.clone(),
                    command_preview: self.command_preview.clone(),
                    cwd_relative: self.cwd_relative.clone(),
                    status: outcome.status.clone(),
                    exit_code: outcome.exit_code,
                    elapsed_ms,
                    artifact_id: outcome.artifact_id.clone(),
                    recorded_at: time::OffsetDateTime::now_utc()
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned()),
                };
                let enqueued = self.shell_manager.enqueue_pending_wakeup_for_handle(
                    &self.workspace_id,
                    &self.session_id,
                    &handle_id,
                    notice,
                );
                let payload = ShellRunFinishedPayload {
                    execution_id: self.execution_id.clone(),
                    handle_id: Some(handle_id.clone()),
                    status: outcome.status.clone(),
                    exit_code: outcome.exit_code,
                    elapsed_ms,
                    artifact_id: outcome.artifact_id.clone(),
                    stdout_bytes: outcome.stdout_bytes,
                    stderr_bytes: outcome.stderr_bytes,
                    truncated: outcome.truncated,
                    wakeup_disposition: if enqueued { "notified" } else { "inline" }
                        .to_owned(),
                };
                self.writer
                    .append_value(
                        RuntimeEventKind::ShellRunFinished,
                        serde_json::to_value(payload).unwrap_or(serde_json::Value::Null),
                    )
                    .await;
                runtime.complete(outcome.terminal);
                let guard = {
                    let mut state = self.shared.lock();
                    state.finished = true;
                    state.abandon_guard.take()
                };
                drop(guard);
            }
            None => {
                let payload = ShellRunFinishedPayload {
                    execution_id: self.execution_id.clone(),
                    handle_id: self.async_handle_id.clone(),
                    status: outcome.status.clone(),
                    exit_code: outcome.exit_code,
                    elapsed_ms,
                    artifact_id: outcome.artifact_id.clone(),
                    stdout_bytes: outcome.stdout_bytes,
                    stderr_bytes: outcome.stderr_bytes,
                    truncated: outcome.truncated,
                    wakeup_disposition: "inline".to_owned(),
                };
                self.writer
                    .append_value(
                        RuntimeEventKind::ShellRunFinished,
                        serde_json::to_value(payload).unwrap_or(serde_json::Value::Null),
                    )
                    .await;
                let mut state = self.shared.lock();
                state.outcome = Some(outcome.result);
                state.finished = true;
                drop(state);
            }
        }
        let _ = self.shared.done_tx.send(true);
    }

    #[cfg(test)]
    async fn run_test_hook(&self) {
        let matched = {
            let guard = SHELL_TEST_RUN_HOOK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard
                .as_ref()
                .filter(|hook| self.command_preview.contains(&hook.command_substring))
                .cloned()
        };
        if let Some(hook) = matched {
            if let Some(gate) = hook.gate {
                gate.notified().await;
            }
            if hook.panic_after_gate {
                panic!("simulated background shell task panic");
            }
        }
    }
}

/// Controllable test seam for deterministic background shell ordering: the
/// spawned execution awaits an optional gate and/or panics once matched by the
/// run's redacted command preview substring.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct ShellTestRunHook {
    pub(crate) command_substring: String,
    pub(crate) gate: Option<Arc<tokio::sync::Notify>>,
    pub(crate) panic_after_gate: bool,
}

#[cfg(test)]
static SHELL_TEST_RUN_HOOK: StdMutex<Option<ShellTestRunHook>> = StdMutex::new(None);

/// Serializes tests that install/clear the process-global [`ShellTestRunHook`]
/// so parallel lib tests can never observe (or clear) another test's hook.
#[cfg(test)]
static SHELL_TEST_RUN_HOOK_SERIAL: std::sync::OnceLock<tokio::sync::Mutex<()>> =
    std::sync::OnceLock::new();

/// Acquires the process-wide hook serial guard; hold the returned guard for the
/// whole test that sets or clears the shell test run hook.
#[cfg(test)]
pub(crate) async fn lock_shell_test_run_hook() -> tokio::sync::MutexGuard<'static, ()> {
    SHELL_TEST_RUN_HOOK_SERIAL
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await
}

#[cfg(test)]
pub(crate) fn set_shell_test_run_hook(hook: Option<ShellTestRunHook>) {
    *SHELL_TEST_RUN_HOOK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = hook;
}

