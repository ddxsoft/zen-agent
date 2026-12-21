//! Admission checks and routing for approved one-shot continuations.
use super::*;

/// Bounded progress queue for shell continuations. Until Task 6 forwards these
/// lines to `ShellRunProgress` runtime events, the receiver is held open for the
/// duration of the execution so progress stays non-blocking and dropped on a
/// full channel.
const SHELL_CONTINUATION_PROGRESS_CHANNEL_CAPACITY: usize = 64;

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
                // v0.31.2: the coordinator enables `cooperative_interrupt` for
                // native shells, which relies on the adapter receiving a cancel
                // token through the `ProgramExecutionObserverHub`. Register the
                // observer for this execution with the coordinator cancellation
                // token before dispatch so native shell cancellation stays a
                // two-phase graceful interrupt instead of stalling until timeout.
                let (observer_guard, _progress_rx) = if matches!(
                    plan.backend(),
                    zen_agent_domain::BackendKind::LinuxNative
                        | zen_agent_domain::BackendKind::WindowsNative
                ) {
                    let execution_id = plan.execution_id().to_string();
                    let (progress_tx, progress_rx) =
                        tokio::sync::mpsc::channel::<ProgramProgressEvent>(
                            SHELL_CONTINUATION_PROGRESS_CHANNEL_CAPACITY,
                        );
                    let guard = self.deps.program_observer_hub.register(
                        execution_id,
                        request.cancellation.clone(),
                        progress_tx,
                    );
                    (Some(guard), Some(progress_rx))
                } else {
                    (None, None)
                };
                let result = Box::pin(async {
                    let output = bridge
                        .execute_shell_one_shot(request)
                        .await
                        .map_err(anyhow::Error::from)?;
                    let output = if output.is_failed() {
                        output
                    } else {
                        let execution_id = plan.execution_id().to_string();
                        let enriched =
                            if plan.process().operation == ProcessOperationKind::ShellReadOnly {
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
                .await;
                drop(observer_guard);
                result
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
}
