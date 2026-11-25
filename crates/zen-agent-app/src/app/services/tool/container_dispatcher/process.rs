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
            ) && plan.process().operation == ProcessOperationKind::OpaqueShell);
        if plan.tool_name() != tool_spec.name || !backend_allowed {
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
