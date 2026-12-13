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

    pub(super) async fn fixed_program_origin_allowed(
        &self,
        session_id: &zen_agent_domain::SessionId,
    ) -> bool {
        matches!(
            self.deps
                .sessions
                .session_authority_restriction(session_id)
                .await,
            Ok(
                zen_agent_domain::SessionAuthorityRestriction::LocalCapable
                    | zen_agent_domain::SessionAuthorityRestriction::Restricted(
                        zen_agent_domain::ExecutionOrigin::LocalInteractive
                            | zen_agent_domain::ExecutionOrigin::Acp
                    )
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
        let execution_summary_override = build_fixed_program_approval_summary(
            reg,
            &snapshot.registry_digest,
            &prepared.subcommand,
            prepared.classification,
            &prepared.plan,
            &prepared.exec,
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
                execution_summary_override: Some(execution_summary_override),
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

fn build_fixed_program_approval_summary(
    program: &zen_agent_domain::ProgramRegistration,
    registry_digest: &zen_agent_domain::SecurityDigest,
    subcommand: &str,
    classification: zen_agent_domain::ProgramSubcommandClass,
    plan: &zen_agent_domain::SandboxExecutionPlan,
    exec: &zen_agent_domain::SandboxExecRequest,
) -> Result<zen_agent_domain::RedactedApprovalSummary> {
    use zen_agent_domain::{
        MountAccess, ProgramSubcommandClass, RedactedApprovalSummary,
        MAX_APPROVAL_SUMMARY_FIELD_BYTES,
    };

    let safe_action = format!("native.program.run:{}:{}", program.id, classification.as_str());
    let mut env_names: Vec<String> = plan.environment().variable_names().iter().cloned().collect();
    env_names.sort();
    let mut secret_names: Vec<String> = plan
        .environment()
        .secret_references()
        .iter()
        .cloned()
        .collect();
    secret_names.sort();
    let network = if program.network.is_empty() {
        "none".to_owned()
    } else {
        program.network.join(",")
    };
    let timeout_secs = plan.resources().wall_clock_ms() / 1000;
    let cwd = plan.working_directory().display_path().to_owned();

    let mut preview_argv: Vec<String> = exec
        .argv()
        .iter()
        .map(|arg| truncate_summary_text(arg, 256))
        .collect();
    let mut display_name = truncate_summary_text(&program.display_name, 128);
    let mut cwd_preview = truncate_summary_text(&cwd, 256);

    let build_arg_json = |argv: &[String], display_name: &str, cwd: &str| {
        serde_json::json!({
            "execution_plan_digest": plan.execution_plan_digest().as_str(),
            "workspace_id": plan.workspace_id(),
            "process_operation": "fixed_program",
            "program_id": program.id,
            "display_name": display_name,
            "subcommand": subcommand,
            "classification": match classification {
                ProgramSubcommandClass::Read => "read",
                ProgramSubcommandClass::Write => "write",
            },
            "argv": argv,
            "cwd": cwd,
            "env_names": env_names,
            "secret_names": secret_names,
            "network": network,
            "isolation": "host native, no network namespace",
            "timeout_secs": timeout_secs,
            "registry_digest": registry_digest.as_str(),
        })
        .to_string()
    };

    let mut argument_shape_json = build_arg_json(&preview_argv, &display_name, &cwd_preview);
    while argument_shape_json.len() > MAX_APPROVAL_SUMMARY_FIELD_BYTES && preview_argv.len() > 1 {
        preview_argv.pop();
        let mut trimmed = preview_argv.clone();
        trimmed.push("[truncated]".to_owned());
        argument_shape_json = build_arg_json(&trimmed, &display_name, &cwd_preview);
    }
    if argument_shape_json.len() > MAX_APPROVAL_SUMMARY_FIELD_BYTES {
        display_name = truncate_summary_text(&display_name, 48);
        cwd_preview = truncate_summary_text(&cwd_preview, 64);
        argument_shape_json = build_arg_json(
            preview_argv.get(..1).unwrap_or(&[]),
            &display_name,
            &cwd_preview,
        );
    }

    let mounts_json = serde_json::Value::Array(
        plan.mounts()
            .iter()
            .map(|mount| {
                serde_json::json!({
                    "target": mount.target(),
                    "access": match mount.access() {
                        MountAccess::ReadOnly => "read_only",
                        MountAccess::ReadWrite => "read_write",
                    },
                })
            })
            .collect(),
    )
    .to_string();
    let network_json = serde_json::json!({ "mode": network }).to_string();
    let resources = plan.resources();
    let resource_json = serde_json::json!({
        "cpu_millis": resources.cpu_millis(),
        "memory_bytes": resources.memory_bytes(),
        "pids": resources.pids(),
        "wall_clock_ms": resources.wall_clock_ms(),
    })
    .to_string();
    let environment_names_json = serde_json::json!({
        "variable_names": env_names,
        "secret_references": secret_names,
    })
    .to_string();

    RedactedApprovalSummary::new(
        safe_action,
        argument_shape_json,
        mounts_json,
        network_json,
        resource_json,
        environment_names_json,
    )
}

fn truncate_summary_text(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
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
