use anyhow::{anyhow, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::ProgramProgressEvent;
use zen_agent_domain::{
    canonical_argv_digest, ProcessOperationKind, ProgramOutcome, ProgramRunRecord, ProgramRunState,
    ProgramSubcommandClass, RuntimeEventKind, ToolBackend, ToolSpec,
};
use zen_agent_ports::{
    MarkProgramRunFinished, ProgramRunStorePort, StoreProgramOutputCommand, ToolExecutionResult,
};

use crate::{
    app::{
        program_async_manager::{
            AsyncWakeupNotice, AutoResumeGateDecision, AutoResumeGateInput,
            AutoResumeSuppressionReason, ProgramAsyncRunManager, ProgramAutoResumeRequest,
            ProgramWakeupProbe,
        },
        sandbox_process_bridge::McpProcessSessionContext,
        scoped_approval_handoff::PreparedSandboxContinuation,
    },
    session::cancellation::TurnExecutionContext,
};

use super::super::admission_gate::parse_normalized_mcp_tool_name;
use super::super::ToolService;

/// Bounded journal-progress queue: a slow journal drops progress lines instead
/// of stalling the child's `stderr` reader.
const PROGRESS_CHANNEL_CAPACITY: usize = 64;
/// Upper bound on draining the progress forwarder after the child exited. The
/// runtime already drains/aborts its `stderr` reader before returning, so this
/// only guards against a wedged journal.
const PROGRESS_FORWARD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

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
                Box::pin(async {
                    let output = bridge
                        .execute_shell_one_shot(request)
                        .await
                        .map_err(anyhow::Error::from)?;
                    let output = if output.is_failed() {
                        output
                    } else {
                        let execution_id = plan.execution_id().to_string();
                        let enriched = if plan.process().operation
                            == ProcessOperationKind::ShellReadOnly
                        {
                            attach_shell_readonly_result_family(
                                &output.output_json,
                                plan.tool_name(),
                            )?
                        } else {
                            output.output_json.clone()
                        };
                        let rewritten = crate::app::shell_output_offload::offload_shell_result(
                            &enriched,
                            crate::app::shell_output_offload::ShellOffloadContext {
                                artifacts: self.deps.program_output_artifacts.as_deref(),
                                workspace_id: plan.workspace_id(),
                                session_id: plan.session_id(),
                                execution_id: &execution_id,
                            },
                        )
                        .await?;
                        ToolExecutionResult::succeeded(rewritten)
                    };
                    Ok((output, None))
                })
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
                bridge
                    .initialize_mcp_stdio_session(
                        &context,
                        &binding,
                        stdio_config.as_ref().unwrap(),
                    )
                    .await?;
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

    /// Closed-loop `write`/`read` dispatch for one approved fixed-program
    /// continuation.
    ///
    /// Ordering is security-relevant and intentionally fail-closed:
    ///
    /// 1. re-verify the tool-name classification, registry/executable plan
    ///    digest, and the approval-bound facts (`program.approval_stale`);
    /// 2. for a `write`, acquire the shared write scope before any store read, so
    ///    recovery and repeat-reason checks cannot race a concurrent write;
    /// 3. re-evaluate the recovery guard against the durable ledger;
    /// 4. re-run `enforce_write_repeat_reason` immediately before the ledger
    ///    insert (TOCTOU window), then persist `STARTED` **before** spawning;
    /// 5. register the progress observer (turn cancellation token) and forward
    ///    redacted progress lines as `program.run.progress`;
    /// 6. always close the ledger row, emit `program.run.unknown` for an
    ///    ambiguous write, and backfill the prior link on a definite recovery.
    async fn execute_fixed_program_continuation(
        &self,
        bridge: std::sync::Arc<crate::app::sandbox_process_bridge::SandboxProcessBridge>,
        continuation: &PreparedSandboxContinuation,
        request: crate::sandbox_execution::CoordinateExecutionRequest,
        audit_session: Option<(&zen_agent_domain::SessionId, &mut i64)>,
    ) -> Result<(
        ToolExecutionResult,
        Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
    )> {
        use crate::app::{
            fixed_program_admission::{
                fixed_program_continuation_binding_from_input,
                fixed_program_normalized_action_digest, fixed_program_scoped_tool_name,
                fixed_program_tool_descriptor_digest, match_subcommand_for_program,
                redact_fixed_program_argv_for_display, resolve_effective_wait_secs,
                verify_fixed_program_continuation_binding, FixedProgramContinuationBinding,
                FixedProgramInput,
            },
            program_async_manager::{AsyncProgramSubmitOutcome, ProgramAsyncRunSpec},
            program_run_recovery::{
                enforce_write_repeat_reason, evaluate_recovery_guard, ProgramWriteScope,
                RecoveryGuardOutcome,
            },
        };

        let plan = continuation.plan();
        let (program_id, approved_classification) =
            parse_fixed_program_tool_name(plan.tool_name())?;
        let program_registry = self
            .deps
            .program_registry
            .as_ref()
            .ok_or_else(|| anyhow!("program.registry_unavailable"))?;
        let snapshot = program_registry.snapshot().await?;
        let reg = snapshot
            .programs
            .get(program_id)
            .ok_or_else(|| anyhow!("program.not_found"))?;
        anyhow::ensure!(
            plan.tool_name() == fixed_program_scoped_tool_name(&reg.id, approved_classification),
            "program.approval_stale"
        );
        // Registry digest / executable identity drift between approval and
        // dispatch is a stale approval, not a new admission decision.
        let expected_digest =
            fixed_program_tool_descriptor_digest(reg, &snapshot.registry_digest)?;
        anyhow::ensure!(
            plan.tool_descriptor_digest() == &expected_digest,
            "program.approval_stale"
        );

        let input: FixedProgramInput = serde_json::from_str(continuation.input_json())?;
        anyhow::ensure!(input.program_id == reg.id, "program.not_found");
        let (subcommand, classification) = match_subcommand_for_program(reg, &input.argv)?;
        anyhow::ensure!(
            classification == approved_classification
                && plan.tool_name() == fixed_program_scoped_tool_name(&reg.id, classification),
            "program.approval_stale"
        );
        let continuation_intent_id = input
            .intent_id
            .as_deref()
            .ok_or_else(|| anyhow!("program.intent_id_invalid"))?;
        let approved_binding = FixedProgramContinuationBinding::from_plan_exec(
            plan,
            continuation.exec(),
            continuation_intent_id,
        )?;
        let recomputed_binding = fixed_program_continuation_binding_from_input(
            reg,
            plan,
            &input,
            continuation_intent_id,
        )?;
        verify_fixed_program_continuation_binding(&approved_binding, &recomputed_binding)?;
        let expected_action_digest = fixed_program_normalized_action_digest(
            &reg.id,
            &subcommand,
            continuation_intent_id,
            continuation.exec().argv(),
        )?;
        anyhow::ensure!(
            expected_action_digest == *plan.normalized_action_digest(),
            "program.approval_stale"
        );
        let model_argv_digest = canonical_argv_digest(&input.argv);

        // Resolve the foreground wait budget and the async decision *before* the
        // ledger row, so an invalid budget never creates a STARTED row and the
        // started audit event can already carry the handle id.
        let effective_timeout_secs = approved_binding.timeout_secs;
        let effective_wait_secs =
            resolve_effective_wait_secs(input.wait_secs, reg, effective_timeout_secs)?;
        let async_handle_id = (reg.async_allowed && effective_wait_secs < effective_timeout_secs)
            .then(|| format!("handle_{}", Uuid::new_v4().simple()));

        let store = self.deps.program_run_store.as_deref();
        if classification == ProgramSubcommandClass::Write && store.is_none() {
            return Err(anyhow!("program.run_store_unavailable"));
        }
        let mut audit_session = audit_session;
        let audit_session_id = audit_session.as_ref().map(|entry| entry.0.clone());

        // Serialize the whole write dispatch (guard evaluation, ledger insert,
        // execution, finish, and prior-link backfill). RAII releases the scope on
        // every early return; on the async path the guard moves into the
        // background task so it outlives this call and is dropped only after
        // `mark_finished`.
        let write_lock_key =
            crate::app::fixed_program_admission::resolve_write_lock_key(reg, &input.argv);
        let max_concurrent_writes = reg.max_concurrent_writes.max(1) as usize;
        let mut write_guard = if classification == ProgramSubcommandClass::Write {
            Some(self.deps.program_write_locks.try_acquire_scoped(
                plan.workspace_id(),
                plan.session_id(),
                &reg.id,
                &write_lock_key,
                max_concurrent_writes,
            )?)
        } else {
            None
        };

        // Re-evaluate the recovery matrix at dispatch time: admission may have
        // run before another write finished ambiguous, or the prior run may have
        // been reconciled in between.
        let recovery = match store {
            Some(store) => {
                evaluate_recovery_guard(
                    store,
                    reg,
                    plan.workspace_id(),
                    plan.session_id(),
                    &subcommand,
                    classification,
                    input.intent_id.as_deref(),
                )
                .await?
            }
            None => RecoveryGuardOutcome::Allowed {
                prior_unknown: None,
            },
        };
        let (recovery_of, ledger_intent_id) = match &recovery {
            RecoveryGuardOutcome::Blocked { prior, next_read } => {
                if let Some(session_id) = audit_session_id.as_ref() {
                    self.emit_program_reconcile_required(
                        session_id,
                        prior,
                        next_read.as_deref(),
                        &subcommand,
                        classification,
                    )
                    .await?;
                }
                return Err(anyhow!(
                    "program.reconcile_required: prior_run_id={} intent_id={} next_read={}",
                    prior.run_id,
                    prior.intent_id,
                    next_read.as_deref().unwrap_or("none")
                ));
            }
            RecoveryGuardOutcome::IntentRequired { prior, next_read } => {
                return Err(anyhow!(
                    "program.intent_required: prior_run_id={} intent_id={} next_read={}",
                    prior.run_id,
                    prior.intent_id,
                    next_read.as_deref().unwrap_or("none")
                ));
            }
            RecoveryGuardOutcome::Recovery {
                recovery_of,
                resolved_intent_id,
                ..
            } => (Some(recovery_of.clone()), resolved_intent_id.clone()),
            RecoveryGuardOutcome::Allowed { .. } => {
                (None, continuation_intent_id.to_owned())
            }
        };

        // TOCTOU re-check immediately before the ledger insert: the admission
        // guard ran before the approval round-trip, so a duplicate successful
        // write may have landed since.
        if classification == ProgramSubcommandClass::Write {
            if let Some(store) = store {
                enforce_write_repeat_reason(
                    store,
                    ProgramWriteScope {
                        workspace_id: plan.workspace_id(),
                        session_id: plan.session_id(),
                        program_id: &reg.id,
                        argv_digest: &model_argv_digest,
                    },
                    classification,
                    input.repeat_reason.as_deref(),
                )
                .await?;
            }
        }

        // Reserve any async slot *before* inserting STARTED into the ledger, so a
        // fifth concurrent request rejected with `program.async_limit_exceeded`
        // never leaks a phantom `STARTED` row that would turn into `outcome_unknown`
        // after a host restart.
        let async_slot_reservation = if async_handle_id.is_some() {
            Some(
                self.deps
                    .program_async_manager
                    .try_reserve_slot(plan.workspace_id(), plan.session_id())?,
            )
        } else {
            None
        };

        let run_id = if crate::app::action_link::enabled(reg)
            && classification == ProgramSubcommandClass::Write
        {
            let request_id = match continuation.authority() {
                zen_agent_ports::ExecutionAuthority::Once { request_id }
                | zen_agent_ports::ExecutionAuthority::Reusable { request_id, .. } => {
                    request_id.to_string()
                }
            };
            let spec = reg
                .effective_pre_confirm_link()
                .ok_or_else(|| anyhow::anyhow!("program.action_link_missing"))?;
            let selector = spec
                .run_selector_env
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("program.action_link_missing"))?;
            let run_id = plan
                .environment_values()
                .get(selector)
                .ok_or_else(|| anyhow::anyhow!("program.action_link_missing"))?;
            crate::app::action_link::activate(
                reg,
                &request_id,
                run_id,
                recovery_of.as_deref(),
                &ledger_intent_id,
            )?;
            run_id.clone()
        } else if let Some(run_var) = reg.trace_env.run_id.as_deref() {
            plan.environment_values()
                .get(run_var)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("program.trace_env_missing"))?
        } else {
            format!("run_{}", Uuid::new_v4().simple())
        };
        let started_at = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned());
        if let Some(store) = store {
            // Independent, durable STARTED commit *before* the child can exist:
            // a crash from here on reconciles to `outcome_unknown` and blocks
            // blind re-submission of a paid write.
            store
                .insert_started(ProgramRunRecord {
                    run_id: run_id.clone(),
                    workspace_id: plan.workspace_id().to_owned(),
                    session_id: plan.session_id().to_owned(),
                    task_id: plan.task_id().to_owned(),
                    program_id: reg.id.clone(),
                    registry_digest: snapshot.registry_digest.clone(),
                    subcommand: subcommand.clone(),
                    classification,
                    // Full post-injection argv with the server-managed
                    // idempotency key masked: the ledger must never persist a
                    // secret, while duplicate detection uses the model digest.
                    argv_json: serde_json::to_string(&redact_fixed_program_argv_for_display(
                        continuation.exec().argv(),
                        None,
                    ))?,
                    // The MODEL argv digest, so a server-injected
                    // `--idempotency-key` cannot disguise a repeated write.
                    argv_digest: model_argv_digest.clone(),
                    intent_id: ledger_intent_id.clone(),
                    recovery_of: recovery_of.clone(),
                    state: ProgramRunState::Started,
                    outcome: None,
                    exit_code: None,
                    elapsed_ms: None,
                    link_json: None,
                    handle_id: None,
                    artifact_refs_json: None,
                    started_at: started_at.clone(),
                    finished_at: None,
                })
                .await?;
        }

        if let Some((session_id, next_seq)) = audit_session.as_mut() {
            let started_payload = serde_json::json!({
                "execution_id": plan.execution_id().to_string(),
                "run_id": run_id,
                "program_id": reg.id,
                "subcommand": subcommand,
                "classification": classification.as_str(),
                "intent_id": ledger_intent_id,
                "recovery_of": recovery_of,
                "argv_digest": model_argv_digest.as_str(),
                "registry_digest": snapshot.registry_digest.as_str(),
                "backend": plan.backend().as_str(),
                "handle_id": async_handle_id,
            })
            .to_string();
            self.deps
                .journal
                .append(
                    session_id,
                    next_seq,
                    RuntimeEventKind::ProgramRunStarted,
                    started_payload,
                )
                .await?;
        }

        // Everything below runs in one owned `'static` execution object: the same
        // code serves the synchronous path and a promoted background handle, so
        // the terminal projection, ledger transition, audit events, and recovery
        // backfill cannot drift between the two.
        let request_cancellation = request.cancellation.clone();
        let execution_id = plan.execution_id().to_string();
        let workspace_id = plan.workspace_id().to_owned();
        let session_id = plan.session_id().to_owned();
        let progress = std::sync::Arc::new(std::sync::Mutex::new(
            std::collections::VecDeque::new(),
        ));
        // Real start of the child execution; `native.program.poll` reports
        // elapsed from here rather than from the promotion.
        let run_started_at = std::time::Instant::now();
        let promoted_marker = std::sync::Arc::new(AtomicBool::new(false));
        let mut execution = FixedProgramRunExecution {
            bridge: bridge.clone(),
            request: Some(request),
            observer_token: request_cancellation,
            program: reg.clone(),
            registry_digest: snapshot.registry_digest.clone(),
            run_id: run_id.clone(),
            subcommand: subcommand.clone(),
            classification,
            ledger_intent_id: ledger_intent_id.clone(),
            recovery_of: recovery_of.clone(),
            handle_id: async_handle_id.clone(),
            execution_id,
            workspace_id: workspace_id.clone(),
            session_id: session_id.clone(),
            store: self.deps.program_run_store.clone(),
            journal: self.deps.journal.clone(),
            program_output_artifacts: self.deps.program_output_artifacts.clone(),
            write_locks: self.deps.program_write_locks.clone(),
            observer_hub: self.deps.program_observer_hub.clone(),
            progress: progress.clone(),
            audit_session: audit_session.as_ref().map(|(session_id, next_sequence_no)| {
                ((*session_id).clone(), **next_sequence_no)
            }),
            prior_unknown: recovery.prior_unknown().cloned(),
            program_async_manager: self.deps.program_async_manager.clone(),
            wakeup_probe: ProgramWakeupProbe {
                sessions: self.deps.sessions.clone(),
                approval_requests: self.deps.approval_requests.clone(),
                tasks: self.deps.tasks.clone(),
                interactions: self.deps.interactions.clone(),
                plan_mode_default: self.deps.plan_mode.default_enabled(),
                team_enforced: self.deps.team_enforced,
            },
            promoted_marker: promoted_marker.clone(),
        };

        // Only a program that opted into async promotion, and only when the
        // caller asks to return before the wall-clock timeout, leaves a handle
        // behind. Every other call keeps the v0.30.1 blocking behaviour and its
        // journal cursor semantics.
        if let (Some(handle_id), Some(slot_reservation)) =
            (async_handle_id.clone(), async_slot_reservation)
        {
            let program_id = reg.id.clone();
            let spec = ProgramAsyncRunSpec {
                workspace_id: workspace_id.clone(),
                session_id: session_id.clone(),
                program_id: program_id.clone(),
                run_id: run_id.clone(),
                handle_id: handle_id.clone(),
                started_at: run_started_at,
                timeout: std::time::Duration::from_secs(effective_timeout_secs),
                store: self.deps.program_run_store.clone(),
                write_lock: write_guard.take(),
                observer: None,
                progress,
                promoted_marker: promoted_marker.clone(),
            };
            let outcome = Box::pin(self.deps.program_async_manager.submit_or_promote_reserved(
                slot_reservation,
                spec,
                effective_wait_secs,
                move |token| {
                    let mut execution = execution;
                    // The background handle is bounded by its own token: ending
                    // the calling turn must never interrupt it.
                    execution.adopt_cancellation_token(token);
                    Box::pin(async move { execution.run_to_completion().await })
                },
            ))
            .await?;
            return match outcome {
                AsyncProgramSubmitOutcome::Finished(result_json) => {
                    Ok((ToolExecutionResult::succeeded(result_json), None))
                }
                AsyncProgramSubmitOutcome::Running { handle_id, run_id } => {
                    let write_in_flight = self.deps.program_write_locks.is_write_in_flight(
                        &workspace_id,
                        &session_id,
                        &program_id,
                    );
                    // Record the promotion in the session audit stream. Include
                    // `line_redacted` + `elapsed_ms` so CLI/TUI projection renders
                    // a valid Notice rather than `MissingField`. A journal failure
                    // must not revoke a handle the model can already use.
                    if let Some((audit_session_id, next_sequence_no)) = audit_session.as_mut() {
                        let elapsed_ms =
                            run_started_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
                        let payload = serde_json::json!({
                            "execution_id": plan.execution_id().to_string(),
                            "run_id": run_id,
                            "program_id": program_id,
                            "subcommand": subcommand,
                            "classification": classification.as_str(),
                            "intent_id": ledger_intent_id,
                            "phase": "running",
                            "handle_id": handle_id,
                            "wait_secs": effective_wait_secs,
                            "timeout_secs": effective_timeout_secs,
                            "elapsed_ms": elapsed_ms,
                            "line_redacted": format!(
                                "promoted to background handle={handle_id} (wait_secs={effective_wait_secs}s)"
                            ),
                        })
                        .to_string();
                        if let Err(error) = self
                            .deps
                            .journal
                            .append(
                                audit_session_id,
                                next_sequence_no,
                                RuntimeEventKind::ProgramRunProgress,
                                payload,
                            )
                            .await
                        {
                            tracing::warn!(
                                run_id = %run_id,
                                error = %error,
                                "failed to append the managed program promotion audit event"
                            );
                        }
                    }
                    let handle = serde_json::json!({
                        "contract_kind": "fixed_program_async_handle/v1",
                        "outcome": "running",
                        "run_id": run_id,
                        "handle_id": handle_id,
                        "program_id": program_id,
                        "subcommand": subcommand,
                        "classification": classification.as_str(),
                        "intent_id": ledger_intent_id,
                        "recovery_of": recovery_of,
                        "next_read": reg.reconcile_subcommand,
                        "timeout_secs": effective_timeout_secs,
                        "wait_secs": effective_wait_secs,
                        "write_in_flight": write_in_flight,
                    })
                    .to_string();
                    Ok((ToolExecutionResult::succeeded(handle), None))
                }
            };
        }

        let result = Box::pin(execution.run_to_completion()).await;
        // Preserve the caller's journal cursor: the store reallocates it when the
        // execution wrote progress/finished events through its own copy.
        if let Some((_, next_sequence_no)) = audit_session {
            *next_sequence_no = execution.audit_cursor();
        }
        let projected = result?;
        Ok((ToolExecutionResult::succeeded(projected), None))
    }
}

/// One owned managed fixed-program execution.
///
/// Owned rather than borrowed from the dispatching turn so the exact same code
/// can run behind the synchronous continuation and inside a promoted background
/// handle: the handle token replaces the turn token, and the shared progress
/// ring buffer feeds `native.program.poll`.
struct FixedProgramRunExecution {
    bridge: std::sync::Arc<crate::app::sandbox_process_bridge::SandboxProcessBridge>,
    request: Option<crate::sandbox_execution::CoordinateExecutionRequest>,
    observer_token: tokio_util::sync::CancellationToken,
    program: zen_agent_domain::ProgramRegistration,
    registry_digest: zen_agent_domain::SecurityDigest,
    run_id: String,
    subcommand: String,
    classification: ProgramSubcommandClass,
    ledger_intent_id: String,
    recovery_of: Option<String>,
    /// Handle id when this run was dispatched on the async-capable path; it is
    /// echoed into the started/finished audit payloads.
    handle_id: Option<String>,
    execution_id: String,
    workspace_id: String,
    session_id: String,
    store: Option<std::sync::Arc<dyn ProgramRunStorePort>>,
    journal: std::sync::Arc<dyn crate::app::contracts::RuntimeEventJournal>,
    program_output_artifacts:
        Option<std::sync::Arc<dyn zen_agent_ports::ProgramOutputArtifactPort>>,
    write_locks: std::sync::Arc<crate::app::program_run_recovery::ProgramWriteLockTable>,
    observer_hub: std::sync::Arc<zen_agent_adapters::ProgramExecutionObserverHub>,
    progress: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
    audit_session: Option<(zen_agent_domain::SessionId, i64)>,
    prior_unknown: Option<ProgramRunRecord>,
    program_async_manager: std::sync::Arc<ProgramAsyncRunManager>,
    wakeup_probe: ProgramWakeupProbe,
    promoted_marker: std::sync::Arc<AtomicBool>,
}

struct ProgramWakeupOutcome {
    disposition: &'static str,
    suppressed_payload: Option<serde_json::Value>,
}

impl FixedProgramRunExecution {
    /// Swaps the handle cancellation token in for the background path; the
    /// synchronous path keeps the calling turn's token.
    fn adopt_cancellation_token(&mut self, token: tokio_util::sync::CancellationToken) {
        if let Some(request) = self.request.as_mut() {
            request.cancellation = token.clone();
        }
        self.observer_token = token;
    }

    fn audit_cursor(&self) -> i64 {
        self.audit_session
            .as_ref()
            .map_or(0, |(_, next_sequence_no)| *next_sequence_no)
    }

    /// Appends a *terminal* audit event without letting a journal failure fail a
    /// run whose ledger row is already closed. The background handle and its
    /// foreground turn can race the same `(session, sequence)` allocation, and a
    /// lost race must never turn a successful run into an error.
    async fn append_terminal_event_best_effort(
        &mut self,
        kind: RuntimeEventKind,
        payload: serde_json::Value,
    ) -> bool {
        let audit_session = self
            .audit_session
            .as_mut()
            .map(|(session_id, next_sequence_no)| (&*session_id, next_sequence_no));
        append_event_best_effort(
            self.journal.as_ref(),
            audit_session,
            &self.run_id,
            kind,
            payload,
        )
        .await
    }

    /// Forwards redacted progress lines into the shared ring buffer (for
    /// `native.program.poll`) and, when the call has an audit session, into the
    /// journal. A journal failure never stalls or fails the child.
    fn spawn_progress_forwarder(
        &self,
        mut progress_rx: tokio::sync::mpsc::Receiver<ProgramProgressEvent>,
    ) -> tokio::task::JoinHandle<()> {
        let journal = self.journal.clone();
        let session_id = self
            .audit_session
            .as_ref()
            .map(|(session_id, _)| session_id.clone());
        let progress = self.progress.clone();
        let execution_id = self.execution_id.clone();
        let run_id = self.run_id.clone();
        let program_id = self.program.id.clone();
        let subcommand = self.subcommand.clone();
        let classification = self.classification.as_str();
        tokio::spawn(async move {
            let mut next_sequence_no = 0i64;
            while let Some(event) = progress_rx.recv().await {
                {
                    let mut buffer = progress
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    buffer.push_back(event.line_redacted().to_owned());
                    if buffer.len() > crate::app::program_async_manager::MAX_PROGRESS_TAIL_LINES
                    {
                        buffer.pop_front();
                    }
                }
                let Some(session_id) = session_id.as_ref() else {
                    continue;
                };
                let payload = serde_json::json!({
                    "execution_id": execution_id,
                    "run_id": run_id,
                    "program_id": program_id,
                    "subcommand": subcommand,
                    "classification": classification,
                    "elapsed_ms": event.elapsed_ms(),
                    "line_redacted": event.line_redacted(),
                })
                .to_string();
                if journal
                    .append(
                        session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::ProgramRunProgress,
                        payload,
                    )
                    .await
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    fn suppressed_wakeup_payload(
        &self,
        handle_id: &str,
        outcome: ProgramOutcome,
        has_stop_directive: bool,
        reason: AutoResumeSuppressionReason,
        notice: &AsyncWakeupNotice,
    ) -> serde_json::Value {
        serde_json::json!({
            "run_id": self.run_id,
            "handle_id": handle_id,
            "program_id": self.program.id,
            "subcommand": self.subcommand,
            "intent_id": self.ledger_intent_id,
            "outcome": outcome.as_str(),
            "reason_code": reason.as_str(),
            "has_stop_directive": has_stop_directive,
            "summary_digest": notice.summary_digest,
        })
    }

    async fn handle_program_wakeup(
        &mut self,
        outcome: ProgramOutcome,
        has_stop_directive: bool,
    ) -> Option<ProgramWakeupOutcome> {
        let handle_id = self.handle_id.clone()?;
        if !self.program.async_allowed {
            return None;
        }
        if !self.promoted_marker.load(Ordering::SeqCst) {
            return None;
        }
        if !self
            .program_async_manager
            .register_terminal_wakeup_once(&self.run_id)
        {
            return None;
        }
        let recorded_at = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned());
        let notice = AsyncWakeupNotice::new(
            &self.run_id,
            &handle_id,
            &self.program.id,
            &self.subcommand,
            outcome,
            has_stop_directive,
            recorded_at,
        );
        let probe = self
            .wakeup_probe
            .snapshot(&self.workspace_id, &self.session_id)
            .await;
        let gate_input = AutoResumeGateInput {
            wakeup_mode: self.program.async_wakeup,
            workspace_id: self.workspace_id.clone(),
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            max_auto_resume_per_session: self.program.max_auto_resume_per_session,
            session_eligible: probe.session_eligible,
            outcome,
            has_stop_directive,
            session_busy_or_pending_approval: probe.session_busy_or_pending_approval,
        };
        match self.program_async_manager.evaluate_auto_resume_gate(gate_input) {
            AutoResumeGateDecision::Allow => {
                let request = ProgramAutoResumeRequest {
                    workspace_id: self.workspace_id.clone(),
                    session_id: self.session_id.clone(),
                    notice: notice.clone(),
                };
                match self.program_async_manager.deliver_auto_resume(request).await {
                    Ok(()) => Some(ProgramWakeupOutcome {
                        disposition: "auto_resumed",
                        suppressed_payload: None,
                    }),
                    Err(error) => {
                        self.program_async_manager
                            .rollback_auto_resume_reservation(
                                &self.workspace_id,
                                &self.session_id,
                                &self.run_id,
                            );
                        let reason = if error.to_string().contains("prompt.turn_busy") {
                            AutoResumeSuppressionReason::SessionBusyOrPendingApproval
                        } else {
                            AutoResumeSuppressionReason::SessionIneligible
                        };
                        let suppressed_payload = self.suppressed_wakeup_payload(
                            &handle_id,
                            outcome,
                            has_stop_directive,
                            reason,
                            &notice,
                        );
                        self.program_async_manager.enqueue_pending_wakeup(
                            &self.workspace_id,
                            &self.session_id,
                            notice,
                        );
                        Some(ProgramWakeupOutcome {
                            disposition: "suppressed",
                            suppressed_payload: Some(suppressed_payload),
                        })
                    }
                }
            }
            AutoResumeGateDecision::Suppress { reason } => {
                let disposition = if reason == AutoResumeSuppressionReason::NotifyOnly {
                    "notified"
                } else {
                    "suppressed"
                };
                let suppressed_payload = (reason != AutoResumeSuppressionReason::NotifyOnly)
                    .then(|| {
                        self.suppressed_wakeup_payload(
                            &handle_id,
                            outcome,
                            has_stop_directive,
                            reason,
                            &notice,
                        )
                    });
                self.program_async_manager.enqueue_pending_wakeup(
                    &self.workspace_id,
                    &self.session_id,
                    notice,
                );
                Some(ProgramWakeupOutcome {
                    disposition,
                    suppressed_payload,
                })
            }
        }
    }

    async fn run_to_completion(&mut self) -> Result<String> {
        let request = self
            .request
            .take()
            .expect("managed program execution request is consumed once");
        let (progress_tx, progress_rx) = tokio::sync::mpsc::channel::<ProgramProgressEvent>(
            PROGRESS_CHANNEL_CAPACITY,
        );
        let observer_guard = self.observer_hub.register(
            self.execution_id.clone(),
            self.observer_token.clone(),
            progress_tx,
        );
        let mut forwarder = Some(self.spawn_progress_forwarder(progress_rx));

        let started_instant = std::time::Instant::now();
        let exec_res = self.bridge.execute_program_one_shot(request).await;
        let elapsed_ms = started_instant.elapsed().as_millis().min(u64::MAX as u128) as u64;

        drop(observer_guard);
        if let Some(forwarder) = forwarder.as_mut() {
            if tokio::time::timeout(PROGRESS_FORWARD_TIMEOUT, &mut *forwarder)
                .await
                .is_err()
            {
                forwarder.abort();
            }
        }

        let coordinated = match exec_res {
            Ok(coordinated) => coordinated,
            Err(err) => {
                let outcome = classify_fixed_program_exec_error(&err);
                mark_fixed_program_run_finished(
                    self.store.as_deref(),
                    &self.run_id,
                    outcome,
                    None,
                    elapsed_ms,
                    None,
                    None,
                )
                .await;
                let wakeup = self.handle_program_wakeup(outcome, false).await;
                let mut finished_payload = serde_json::json!({
                    "execution_id": self.execution_id,
                    "run_id": self.run_id,
                    "program_id": self.program.id,
                    "subcommand": self.subcommand,
                    "classification": self.classification.as_str(),
                    "intent_id": self.ledger_intent_id,
                    "recovery_of": self.recovery_of,
                    "handle_id": self.handle_id,
                    "outcome": outcome.as_str(),
                    "reason_code": err.reason_code(),
                    "exit_code": serde_json::Value::Null,
                    "timed_out": false,
                    "redacted_secret_count": 0,
                    "elapsed_ms": elapsed_ms,
                    "registry_digest": self.registry_digest.as_str(),
                });
                if let Some(wakeup) = &wakeup {
                    finished_payload["wakeup_disposition"] =
                        serde_json::Value::String(wakeup.disposition.to_owned());
                }
                self.append_terminal_event_best_effort(
                    RuntimeEventKind::ProgramRunFinished,
                    finished_payload,
                )
                .await;
                if let Some(suppressed_payload) = wakeup.and_then(|wakeup| wakeup.suppressed_payload)
                {
                    self.append_terminal_event_best_effort(
                        RuntimeEventKind::ProgramWakeupSuppressed,
                        suppressed_payload,
                    )
                    .await;
                }
                if outcome == ProgramOutcome::OutcomeUnknown {
                    let unknown_payload = serde_json::json!({
                        "run_id": self.run_id,
                        "intent_id": self.ledger_intent_id,
                        "program_id": self.program.id,
                        "subcommand": self.subcommand,
                        "classification": self.classification.as_str(),
                        "outcome": outcome.as_str(),
                        "handle_id": self.handle_id,
                        "next_read": self.program.reconcile_subcommand,
                        "reason_code": err.reason_code(),
                        "elapsed_ms": elapsed_ms,
                    });
                    self.append_terminal_event_best_effort(
                        RuntimeEventKind::ProgramRunUnknown,
                        unknown_payload,
                    )
                    .await;
                }
                return Err(anyhow::Error::from(err));
            }
        };

        let timed_out = coordinated.output.timed_out();
        let write_in_flight = self.classification == ProgramSubcommandClass::Read
            && self.write_locks.is_write_in_flight(
                &self.workspace_id,
                &self.session_id,
                &self.program.id,
            );
        let mut projected = crate::app::program_service::project_coordinated_fixed_program_result(
            &self.program,
            &self.registry_digest,
            &self.subcommand,
            self.classification,
            &coordinated,
            timed_out,
            elapsed_ms,
            crate::app::program_service::FixedProgramRunContext {
                run_id: Some(&self.run_id),
                intent_id: Some(&self.ledger_intent_id),
                recovery_of: self.recovery_of.as_deref(),
                session_id: Some(&self.session_id),
                workspace_id: Some(&self.workspace_id),
                write_in_flight,
            },
        );
        // Redacted large-output offload (v0.30.2 spec §3.2). The executor has
        // already replaced every credential literal with `[REDACTED]`, so the
        // bytes handed to the session-scoped store are exactly the safe
        // projection. A store failure is logged and degrades to the bounded
        // inline summary; it must never fail the tool call.
        let mut artifact_refs_json = None;
        if self.program.offload_large_output
            && (coordinated.output.truncated()
                || coordinated.output.stdout().len() as u64
                    > self.program.output_inline_budget_bytes
                || coordinated.output.stderr().len() as u64
                    > self.program.output_inline_budget_bytes)
        {
            if let Some(artifacts) = self.program_output_artifacts.as_deref() {
                match artifacts
                    .store_run_output(StoreProgramOutputCommand {
                        workspace_id: self.workspace_id.clone(),
                        session_id: self.session_id.clone(),
                        run_id: self.run_id.clone(),
                        stdout: String::from_utf8_lossy(coordinated.output.stdout()).into_owned(),
                        stderr: String::from_utf8_lossy(coordinated.output.stderr()).into_owned(),
                        redacted_secret_count: coordinated.output.redacted_secret_count() as u64,
                        executor_truncated: coordinated.output.truncated(),
                        max_bytes: self.program.program_output_offload_max_bytes,
                    })
                    .await
                {
                    Ok(stored) => {
                        projected["output_artifacts"] = serde_json::to_value(&stored)?;
                        artifact_refs_json = Some(serde_json::to_string(&stored)?);
                    }
                    Err(error) => {
                        tracing::warn!(
                            run_id = %self.run_id,
                            program_id = %self.program.id,
                            error = %error,
                            "failed to offload managed program output; returning the bounded inline summary"
                        );
                    }
                }
            }
        }
        let outcome = projected["outcome"]
            .as_str()
            .and_then(|value| ProgramOutcome::parse_canonical(value).ok())
            .unwrap_or(ProgramOutcome::Failed);
        let link_json = projected
            .get("link")
            .filter(|link| link.is_object())
            .map(|link| link.to_string());

        mark_fixed_program_run_finished(
            self.store.as_deref(),
            &self.run_id,
            outcome,
            Some(coordinated.output.exit_code()),
            elapsed_ms,
            link_json,
            artifact_refs_json,
        )
        .await;

        let has_stop_directive = projected
            .get("stop_directive")
            .and_then(|directive| directive.get("must_stop"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let wakeup = self
            .handle_program_wakeup(outcome, has_stop_directive)
            .await;
        let mut finished_payload = serde_json::json!({
            "execution_id": self.execution_id,
            "run_id": self.run_id,
            "program_id": self.program.id,
            "subcommand": self.subcommand,
            "classification": self.classification.as_str(),
            "intent_id": self.ledger_intent_id,
            "recovery_of": self.recovery_of,
            "handle_id": self.handle_id,
            "outcome": projected["outcome"],
            "reason_code": projected["reason_code"],
            "exit_code": coordinated.output.exit_code(),
            "timed_out": timed_out,
            "interrupted": coordinated.output.interrupted(),
            "redacted_secret_count": coordinated.output.redacted_secret_count(),
            "elapsed_ms": elapsed_ms,
            "registry_digest": self.registry_digest.as_str(),
        });
        if let Some(wakeup) = &wakeup {
            finished_payload["wakeup_disposition"] =
                serde_json::Value::String(wakeup.disposition.to_owned());
        }
        self.append_terminal_event_best_effort(
            RuntimeEventKind::ProgramRunFinished,
            finished_payload,
        )
        .await;
        if let Some(suppressed_payload) = wakeup.and_then(|wakeup| wakeup.suppressed_payload) {
            self.append_terminal_event_best_effort(
                RuntimeEventKind::ProgramWakeupSuppressed,
                suppressed_payload,
            )
            .await;
        }

        if outcome == ProgramOutcome::OutcomeUnknown {
            let unknown_payload = serde_json::json!({
                "run_id": self.run_id,
                "intent_id": self.ledger_intent_id,
                "program_id": self.program.id,
                "subcommand": self.subcommand,
                "classification": self.classification.as_str(),
                "outcome": outcome.as_str(),
                "next_read": projected["next_read"],
                "exit_code": coordinated.output.exit_code(),
                "timed_out": timed_out,
                "elapsed_ms": elapsed_ms,
            });
            self.append_terminal_event_best_effort(
                RuntimeEventKind::ProgramRunUnknown,
                unknown_payload,
            )
            .await;
        }

        if let (Some(prior), Some(prior_run_id)) =
            (self.prior_unknown.as_ref(), self.recovery_of.as_deref())
        {
            if is_definite_fixed_program_outcome(outcome) {
                if let Some(store) = self.store.as_deref() {
                    let updated_link = updated_prior_link_json(
                        &self.program,
                        prior,
                        &projected,
                        outcome,
                        &self.run_id,
                    );
                    match store
                        .update_prior_link_recovery(prior_run_id, &updated_link)
                        .await
                    {
                        Ok(true) => {
                            let recovered_payload = serde_json::json!({
                                "prior_run_id": prior_run_id,
                                "recovery_run_id": self.run_id,
                                "intent_id": self.ledger_intent_id,
                                "outcome": outcome.as_str(),
                                "next_read": projected["next_read"],
                            });
                            self.append_terminal_event_best_effort(
                                RuntimeEventKind::ProgramRunRecovered,
                                recovered_payload,
                            )
                            .await;
                        }
                        Ok(false) => {
                            tracing::warn!(
                                prior_run_id,
                                run_id = %self.run_id,
                                "program recovery run finished but the prior link row was missing"
                            );
                        }
                        Err(error) => {
                            tracing::error!(
                                prior_run_id,
                                run_id = %self.run_id,
                                error = %error,
                                "failed to backfill the prior program run link"
                            );
                        }
                    }
                }
            }
        }

        Ok(projected.to_string())
    }
}

/// Best-effort terminal audit append.
///
/// A journal failure (including a `(session_id, sequence_no)` UNIQUE race with a
/// concurrent turn writer) must never change the tool result once the ledger row
/// is terminal; the failure is logged and the run keeps its real outcome.
async fn append_event_best_effort(
    journal: &dyn crate::app::contracts::RuntimeEventJournal,
    audit_session: Option<(&zen_agent_domain::SessionId, &mut i64)>,
    run_id: &str,
    kind: RuntimeEventKind,
    payload: serde_json::Value,
) -> bool {
    let Some((session_id, next_sequence_no)) = audit_session else {
        return true;
    };
    let event_kind = kind.as_str();
    match journal
        .append(session_id, next_sequence_no, kind, payload.to_string())
        .await
    {
        Ok(_) => true,
        Err(error) => {
            tracing::warn!(
                run_id,
                event_kind,
                error = %error,
                "terminal managed program audit event failed; keeping the ledger terminal state"
            );
            false
        }
    }
}

/// Persists the terminal ledger transition and never propagates a store failure
/// into the tool result: a stuck `STARTED` row is conservatively reconciled to
/// `outcome_unknown` on the next startup, which is safer than reporting a false
/// terminal outcome.
#[allow(clippy::too_many_arguments)]
async fn mark_fixed_program_run_finished(
    store: Option<&dyn ProgramRunStorePort>,
    run_id: &str,
    outcome: ProgramOutcome,
    exit_code: Option<i32>,
    elapsed_ms: u64,
    link_json: Option<String>,
    artifact_refs_json: Option<String>,
) {
    let Some(store) = store else {
        return;
    };
    let finished_at = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned());
    if let Err(error) = store
        .mark_finished(MarkProgramRunFinished {
            run_id: run_id.to_owned(),
            outcome,
            exit_code,
            elapsed_ms,
            link_json,
            artifact_refs_json,
            finished_at,
        })
        .await
    {
        tracing::error!(
            run_id,
            error = %error,
            "failed to close the managed program run ledger row"
        );
    }
}

/// Parses `native.program.run:<program_id>:<read|write>` into the declared
/// program identity and the approved subcommand classification.
fn parse_fixed_program_tool_name(
    tool_name: &str,
) -> Result<(&str, ProgramSubcommandClass)> {
    let rest = tool_name
        .strip_prefix("native.program.run:")
        .ok_or_else(|| anyhow!("approval.execution_admission_denied"))?;
    if let Some(program_id) = rest.strip_suffix(":read") {
        anyhow::ensure!(!program_id.is_empty(), "approval.execution_admission_denied");
        return Ok((program_id, ProgramSubcommandClass::Read));
    }
    if let Some(program_id) = rest.strip_suffix(":write") {
        anyhow::ensure!(!program_id.is_empty(), "approval.execution_admission_denied");
        return Ok((program_id, ProgramSubcommandClass::Write));
    }
    Err(anyhow!("approval.execution_admission_denied"))
}

/// Conservative ledger classification of a coordinator error.
///
/// `StartAmbiguous` (the child may have started) becomes `outcome_unknown` and
/// therefore blocks blind re-submission; a cancellation that never produced a
/// process becomes `interrupted`; everything else is a definite failure.
fn classify_fixed_program_exec_error(
    error: &crate::sandbox_execution::CoordinatorError,
) -> ProgramOutcome {
    match error.reason_code() {
        crate::sandbox_execution::REASON_START_AMBIGUOUS => ProgramOutcome::OutcomeUnknown,
        crate::sandbox_execution::REASON_CANCELLED => ProgramOutcome::Interrupted,
        _ => ProgramOutcome::Failed,
    }
}

/// Explicit reconciliation-closing whitelist: only `succeeded` or `not_found`
/// closes an unresolved prior run, matching `link_is_unresolved` in the SQLite
/// ledger store.
fn is_definite_fixed_program_outcome(outcome: ProgramOutcome) -> bool {
    matches!(outcome, ProgramOutcome::Succeeded | ProgramOutcome::NotFound)
}

/// Backfills the prior run's stored link with the recovery observation, the
/// projected `nextRead`, and the server-assigned `lastRecoveryRunId`.
fn updated_prior_link_json(
    reg: &zen_agent_domain::ProgramRegistration,
    prior: &ProgramRunRecord,
    projected: &serde_json::Value,
    outcome: ProgramOutcome,
    run_id: &str,
) -> String {
    let mut link = prior
        .link_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .filter(|value| value.is_object())
        .or_else(|| {
            projected
                .get("link")
                .filter(|value| value.is_object())
                .cloned()
        })
        .unwrap_or_else(|| serde_json::json!({}));
    if let Some(object) = link.as_object_mut() {
        let schema_version = projected
            .pointer("/link/schemaVersion")
            .and_then(serde_json::Value::as_str)
            .filter(|v| !v.is_empty())
            .or(reg.link_schema_version.as_deref())
            .unwrap_or("zen.program.link/v1");
        object
            .entry("schemaVersion".to_owned())
            .or_insert_with(|| serde_json::Value::String(schema_version.to_owned()));
        object
            .entry("intentId".to_owned())
            .or_insert_with(|| serde_json::Value::String(prior.intent_id.clone()));
        object
            .entry("zenSessionId".to_owned())
            .or_insert_with(|| serde_json::Value::String(prior.session_id.clone()));
        object
            .entry("workspaceRef".to_owned())
            .or_insert_with(|| serde_json::Value::String(prior.workspace_id.clone()));
        object
            .entry("fields".to_owned())
            .or_insert_with(|| serde_json::json!({}));
        object
            .entry("unresolvedFields".to_owned())
            .or_insert_with(|| serde_json::json!([]));
        object.insert(
            "lastObservation".to_owned(),
            serde_json::Value::String(outcome.as_str().to_owned()),
        );
        object.insert("nextRead".to_owned(), projected["next_read"].clone());
        object.insert(
            "lastRecoveryRunId".to_owned(),
            serde_json::Value::String(run_id.to_owned()),
        );
    }
    link.to_string()
}

pub(crate) fn process_backend_requires_v0200_authority(backend: &ToolBackend) -> bool {
    matches!(
        backend,
        ToolBackend::LocalSkillExecutable
            | ToolBackend::LocalPluginExecutable
            | ToolBackend::McpStdio
    )
}

pub(crate) fn trusted_mcp_process_session_context(
    normalized_tool_name: &str,
    workspace_id: &str,
    application_session_id: &str,
) -> Result<McpProcessSessionContext> {
    let (server_id, _) = parse_normalized_mcp_tool_name(normalized_tool_name)?;
    McpProcessSessionContext::new(server_id, workspace_id, application_session_id)
        .map_err(|error| anyhow!(error.reason_code().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    /// Journal double that rejects every append, modelling a lost
    /// `(session_id, sequence_no)` allocation race with a concurrent writer.
    struct FailingJournal;

    #[async_trait]
    impl crate::app::contracts::RuntimeEventJournal for FailingJournal {
        async fn archivist_latest_sequence(
            &self,
            _session_id: &zen_agent_domain::SessionId,
        ) -> Result<i64> {
            anyhow::bail!("unused by this test")
        }

        async fn archivist_metrics(
            &self,
            _session_id: &zen_agent_domain::SessionId,
            _after: i64,
            _through: i64,
        ) -> Result<zen_agent_domain::MemoryArchivistWindowMetrics> {
            anyhow::bail!("unused by this test")
        }

        async fn archivist_page(
            &self,
            _session_id: &zen_agent_domain::SessionId,
            _after: i64,
            _through: i64,
            _limit: usize,
        ) -> Result<Vec<zen_agent_domain::RuntimeEventRecord>> {
            anyhow::bail!("unused by this test")
        }

        async fn archivist_verdicts(
            &self,
            _session_id: &zen_agent_domain::SessionId,
            _task_ids: &[String],
            _through: i64,
        ) -> Result<Vec<zen_agent_domain::RuntimeEventRecord>> {
            anyhow::bail!("unused by this test")
        }

        async fn append(
            &self,
            _session_id: &zen_agent_domain::SessionId,
            _next_sequence_no: &mut i64,
            _event_kind: RuntimeEventKind,
            _payload_json: String,
        ) -> Result<zen_agent_domain::RuntimeEventRecord> {
            anyhow::bail!("runtime_events.sequence_conflict")
        }

        async fn list(
            &self,
            _session_id: &zen_agent_domain::SessionId,
        ) -> Result<Vec<zen_agent_domain::RuntimeEventRecord>> {
            anyhow::bail!("unused by this test")
        }
    }

    #[tokio::test]
    async fn terminal_audit_failure_never_propagates_or_panics() {
        let journal = FailingJournal;
        let session_id = zen_agent_domain::SessionId(uuid::Uuid::new_v4());
        let mut cursor = 0i64;
        let appended = append_event_best_effort(
            &journal,
            Some((&session_id, &mut cursor)),
            "run_terminal_audit",
            RuntimeEventKind::ProgramRunFinished,
            serde_json::json!({"outcome": "succeeded"}),
        )
        .await;
        assert!(
            !appended,
            "a failed terminal append must be reported as not appended"
        );
        // Reaching this point without a panic or a propagated error is the
        // contract: the terminal ledger state and tool result survive a lost
        // sequence-allocation race.
    }
}
