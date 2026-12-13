use anyhow::{anyhow, Result};
use uuid::Uuid;
use zen_agent_domain::{ToolBackend, ToolSpec};
use zen_agent_ports::ToolExecutionResult;

use crate::{
    app::{
        sandbox_process_bridge::McpProcessSessionContext,
        scoped_approval_handoff::PreparedSandboxContinuation,
    },
    session::cancellation::TurnExecutionContext,
};

use super::super::admission_gate::parse_normalized_mcp_tool_name;
use super::super::ToolService;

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
        use zen_agent_domain::{ExecutionMode, LeaseNonce, LeaseOwnerToken, ProcessOperationKind};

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
        let backend_allowed = plan.backend() == zen_agent_domain::BackendKind::Docker
            || (matches!(
                plan.backend(),
                zen_agent_domain::BackendKind::LinuxNative
                    | zen_agent_domain::BackendKind::WindowsNative
            ) && matches!(
                plan.process().operation,
                ProcessOperationKind::OpaqueShell | ProcessOperationKind::FixedProgram
            ));
        let tool_name_ok = if plan.process().operation == ProcessOperationKind::FixedProgram {
            tool_spec.name == crate::app::fixed_program_admission::FIXED_PROGRAM_TOOL_NAME
                && plan.tool_name().starts_with("native.program.run:")
                && (plan.tool_name().ends_with(":read") || plan.tool_name().ends_with(":write"))
        } else {
            plan.tool_name() == tool_spec.name
        };
        if !tool_name_ok || !backend_allowed {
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
            (ProcessOperationKind::OpaqueShell, ExecutionMode::OneShot) => bridge
                .execute_shell_one_shot(request)
                .await
                .map(|output| (output, None))
                .map_err(anyhow::Error::from),
            (ProcessOperationKind::FixedProgram, ExecutionMode::OneShot) => {
                self.execute_fixed_program_continuation(
                    bridge,
                    &continuation,
                    request,
                    audit_session,
                )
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

    async fn execute_fixed_program_continuation(
        &self,
        bridge: &crate::app::sandbox_process_bridge::SandboxProcessBridge,
        continuation: &PreparedSandboxContinuation,
        request: crate::sandbox_execution::CoordinateExecutionRequest,
        mut audit_session: Option<(&zen_agent_domain::SessionId, &mut i64)>,
    ) -> Result<(
        ToolExecutionResult,
        Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
    )> {
        use crate::app::{
            fixed_program_admission::{
                fixed_program_tool_descriptor_digest, match_subcommand_for_program,
                FixedProgramInput,
            },
            program_service::project_coordinated_fixed_program_result,
        };
        use zen_agent_domain::{ProgramSubcommandClass, RuntimeEventKind};

        let plan = continuation.plan();
        let program_id = plan
            .tool_name()
            .strip_prefix("native.program.run:")
            .and_then(|rest| rest.strip_suffix(":read"))
            .filter(|id| !id.is_empty())
            .ok_or_else(|| anyhow!("approval.execution_admission_denied"))?;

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
        let expected_digest =
            fixed_program_tool_descriptor_digest(reg, &snapshot.registry_digest)?;
        anyhow::ensure!(
            plan.tool_descriptor_digest() == &expected_digest,
            "program.registry_changed"
        );

        let input: FixedProgramInput = serde_json::from_str(continuation.input_json())?;
        anyhow::ensure!(input.program_id == reg.id, "program.not_found");
        let (subcommand, classification) = match_subcommand_for_program(reg, &input.argv)?;
        anyhow::ensure!(
            classification == ProgramSubcommandClass::Read,
            "program.write_disabled"
        );

        if let Some((session_id, next_seq)) = audit_session.as_mut() {
            let started_payload = serde_json::json!({
                "execution_id": plan.execution_id().to_string(),
                "program_id": reg.id,
                "subcommand": subcommand,
                "classification": classification.as_str(),
                "registry_digest": snapshot.registry_digest.as_str(),
                "backend": plan.backend().as_str(),
            })
            .to_string();
            self.deps
                .journal
                .append(
                    session_id,
                    *next_seq,
                    RuntimeEventKind::ProgramRunStarted,
                    started_payload,
                )
                .await?;
        }

        let started_at = std::time::Instant::now();
        let exec_res = bridge.execute_program_one_shot(request).await;
        let elapsed_ms = started_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let coordinated = match exec_res {
            Ok(coordinated) => coordinated,
            Err(err) => {
                if let Some((session_id, next_seq)) = audit_session {
                    let finished_payload = serde_json::json!({
                        "execution_id": plan.execution_id().to_string(),
                        "program_id": reg.id,
                        "subcommand": subcommand,
                        "classification": classification.as_str(),
                        "outcome": "failed",
                        "reason_code": err.reason_code(),
                        "exit_code": serde_json::Value::Null,
                        "timed_out": false,
                        "redacted_secret_count": 0,
                        "elapsed_ms": elapsed_ms,
                        "registry_digest": snapshot.registry_digest.as_str(),
                    })
                    .to_string();
                    self.deps
                        .journal
                        .append(
                            session_id,
                            next_seq,
                            RuntimeEventKind::ProgramRunFinished,
                            finished_payload,
                        )
                        .await?;
                }
                return Err(anyhow::Error::from(err));
            }
        };
        let timed_out = coordinated.output.timed_out();

        let projected = project_coordinated_fixed_program_result(
            reg,
            &snapshot.registry_digest,
            &subcommand,
            classification,
            &coordinated,
            timed_out,
            elapsed_ms,
        );

        if let Some((session_id, next_seq)) = audit_session {
            let finished_payload = serde_json::json!({
                "execution_id": plan.execution_id().to_string(),
                "program_id": reg.id,
                "subcommand": subcommand,
                "classification": classification.as_str(),
                "outcome": projected["outcome"],
                "reason_code": projected["reason_code"],
                "exit_code": coordinated.output.exit_code(),
                "timed_out": timed_out,
                "redacted_secret_count": coordinated.output.redacted_secret_count(),
                "elapsed_ms": elapsed_ms,
                "registry_digest": snapshot.registry_digest.as_str(),
            })
            .to_string();
            self.deps
                .journal
                .append(
                    session_id,
                    next_seq,
                    RuntimeEventKind::ProgramRunFinished,
                    finished_payload,
                )
                .await?;
        }

        Ok((ToolExecutionResult::succeeded(projected.to_string()), None))
    }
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
