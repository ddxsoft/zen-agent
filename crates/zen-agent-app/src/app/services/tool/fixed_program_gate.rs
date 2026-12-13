use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    BackendHealth, BackendKind, PolicyDecision, PolicyDecisionOutcome, ToolRuntimeContractKind,
    ToolRuntimeOutcome,
};

use crate::{
    app::{
        core_types::{
            PolicyToolApprovalOutcome, RegisteredToolCallAppOutcome, ScopedProcessApprovalRequest,
            ToolCallExecutionOutcome,
        },
        fixed_program_admission::{
            fixed_program_display_command, prepare_fixed_program, FixedProgramBuildContext,
            FixedProgramInput, FIXED_PROGRAM_TOOL_NAME,
        },
        scoped_approval_handoff::{ScopedApprovalAdmission, ScopedApprovalHandoffInput},
    },
    session::cancellation::TurnExecutionContext,
    task::workflow::tool_calls::ParsedToolPrompt,
};

use super::ToolService;

impl ToolService {
    pub(super) async fn fixed_program_backend_is_native_local(&self) -> bool {
        let Some(bridge) = self.deps.sandbox_process_bridge.as_ref() else {
            return false;
        };
        matches!(
            bridge.backend_health().await,
            BackendHealth::Ready(attestation)
                if matches!(
                    attestation.backend(),
                    BackendKind::LinuxNative | BackendKind::WindowsNative
                )
        )
    }

    pub(super) async fn fail_fixed_program_admission(
        &self,
        session: &zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_name: String,
        reason_code: impl Into<String>,
        message: impl Into<String>,
        mut next_sequence_no: i64,
    ) -> Result<ToolCallExecutionOutcome> {
        let reason_code = reason_code.into();
        let message = message.into();
        self.append_non_executed_tool_outcome(
            &session.session_id,
            &mut next_sequence_no,
            &executing_task.task_id,
            &executing_task.turn_id,
            tool_name,
            ToolRuntimeOutcome::Rejected,
            ToolRuntimeContractKind::ToolFailed,
            reason_code.clone(),
            message,
            reason_code.clone(),
        )
        .await?;
        let transition = self.mark_tool_failed(
            &session.session_id,
            executing_task,
            reason_code.clone(),
            &mut next_sequence_no,
        );
        Ok(ToolCallExecutionOutcome::Failed(
            self.tool_failure_outcome(reason_code, vec![transition]),
        ))
    }

    pub(crate) async fn admit_fixed_program(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool_prompt: &ParsedToolPrompt,
        completion_mode: &str,
        sandbox_profile_name: &str,
        estimated_tool_units: u32,
    ) -> Result<ScopedApprovalAdmission> {
        anyhow::ensure!(
            tool_prompt.requested_tool_name == FIXED_PROGRAM_TOOL_NAME
                && self.session_workspace.is_none()
                && !self.deps.team_enforced,
            "program.team_edition_denied"
        );
        let program_registry = self
            .deps
            .program_registry
            .as_ref()
            .ok_or_else(|| anyhow!("program.registry_unavailable"))?;
        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("program.backend_unsupported"))?;
        let handoff = self
            .deps
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let attestation = match bridge.backend_health().await {
            BackendHealth::Ready(attestation)
                if matches!(
                    attestation.backend(),
                    BackendKind::LinuxNative | BackendKind::WindowsNative
                ) =>
            {
                attestation
            }
            _ => return Err(anyhow!("program.backend_unsupported")),
        };
        let input: FixedProgramInput =
            serde_json::from_str(&tool_prompt.input_json).map_err(|_| anyhow!("program.input_invalid"))?;
        let snapshot = program_registry.snapshot().await?;
        let reg = snapshot
            .programs
            .get(&input.program_id)
            .ok_or_else(|| anyhow!("program.not_found"))?;
        let restriction = self
            .deps
            .sessions
            .session_authority_restriction(&session.session_id)
            .await?;
        let ingress =
            crate::session::api::TrustedIngressContext::from_session_restriction(restriction);
        let origin = ingress
            .origin()
            .ok_or_else(|| anyhow!("approval.ingress.unclassified"))?;
        let prepared = prepare_fixed_program(
            reg,
            &snapshot.registry_digest,
            &tool_prompt.input_json,
            FixedProgramBuildContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                authorization_root: session.authorization_root.clone(),
                origin,
                attestation,
                ttl_policy: handoff.ttl_policy().clone(),
                now: OffsetDateTime::now_utc(),
                read_session_grant_allowed: ingress.allows_reusable()
                    && reg.read_session_grant_allowed,
            },
        )?;
        let (reusable_candidate, reusable_coverage) =
            if origin == zen_agent_domain::ExecutionOrigin::LocalInteractive
                && ingress.allows_reusable()
            {
                (prepared.reusable_candidate, prepared.reusable_coverage)
            } else {
                (None, None)
            };
        handoff
            .admit(ScopedApprovalHandoffInput {
                ingress,
                plan: prepared.plan,
                exec: prepared.exec,
                staging_spec: None,
                turn_id: task.turn_id.clone(),
                tool_call_id: tool_prompt
                    .provider_tool_call_id
                    .clone()
                    .unwrap_or_else(|| Uuid::new_v4().to_string()),
                input_json: tool_prompt.input_json.clone(),
                completion_mode: completion_mode.to_owned(),
                sandbox_profile_name: sandbox_profile_name.to_owned(),
                estimated_tool_units,
                reusable_candidate,
                reusable_coverage,
                now: OffsetDateTime::now_utc(),
            })
            .await
    }

    pub(super) async fn execute_fixed_program_gate(
        &self,
        turn_context: Option<TurnExecutionContext>,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        policy_decision: PolicyDecision,
        next_sequence_no: i64,
        completion_mode: String,
    ) -> Result<ToolCallExecutionOutcome> {
        if self.session_workspace.is_some() || self.deps.team_enforced {
            return self
                .fail_fixed_program_admission(
                    &session,
                    executing_task,
                    tool_prompt.requested_tool_name,
                    "program.team_edition_denied",
                    "Managed CLI execution is only allowed in personal edition.",
                    next_sequence_no,
                )
                .await;
        }
        if !self.fixed_program_backend_is_native_local().await {
            return self
                .fail_fixed_program_admission(
                    &session,
                    executing_task,
                    tool_prompt.requested_tool_name,
                    "program.backend_unsupported",
                    "Managed CLI execution requires a verified local native sandbox backend.",
                    next_sequence_no,
                )
                .await;
        }
        let admission = match self
            .admit_fixed_program(
                &session,
                &executing_task,
                &tool_prompt,
                &completion_mode,
                &policy_decision.sandbox_profile_name,
                policy_decision.estimated_tool_units,
            )
            .await
        {
            Ok(admission) => admission,
            Err(err) => {
                let err_str = err.to_string();
                let reason_code = extract_fixed_program_reason_code(&err_str);
                return self
                    .fail_fixed_program_admission(
                        &session,
                        executing_task,
                        tool_prompt.requested_tool_name,
                        reason_code,
                        err_str,
                        next_sequence_no,
                    )
                    .await;
            }
        };
        match admission {
            ScopedApprovalAdmission::Reusable(continuation) => {
                let outcome = self
                    .execute_allowed_tool_request(
                        turn_context,
                        session,
                        executing_task,
                        tool_prompt,
                        PolicyDecision {
                            outcome: PolicyDecisionOutcome::Allow,
                            ..policy_decision
                        },
                        next_sequence_no,
                        None,
                        Some(continuation),
                        None,
                        None,
                        None,
                    )
                    .await?;
                Ok(self.tool_execution_result_to_call_outcome(outcome))
            }
            ScopedApprovalAdmission::Waiting(snapshot) => {
                let outcome = self
                    .deps
                    .approvals
                    .request_scoped_process_approval(ScopedProcessApprovalRequest {
                        session,
                        task: executing_task,
                        request_id: snapshot.request_id,
                        tool_call_id: snapshot.tool_call_id,
                        tool_name: tool_prompt.requested_tool_name,
                        command: fixed_program_display_command(&tool_prompt.input_json),
                        sequence_start: next_sequence_no,
                    })
                    .await?;
                match outcome {
                    PolicyToolApprovalOutcome::WaitingApproval(approval) => {
                        Ok(ToolCallExecutionOutcome::Completed(
                            RegisteredToolCallAppOutcome::WaitingApproval(approval),
                        ))
                    }
                    _ => Err(anyhow!("approval.scoped_remembered_authority_forbidden")),
                }
            }
        }
    }
}

fn extract_fixed_program_reason_code(err: &str) -> String {
    err.split_whitespace()
        .find(|tok| {
            tok.starts_with("program.")
                || tok.starts_with("approval.")
                || tok.starts_with("sandbox.")
        })
        .map(|tok| tok.trim_end_matches(':').to_owned())
        .unwrap_or_else(|| "program.admission_failed".to_owned())
}
