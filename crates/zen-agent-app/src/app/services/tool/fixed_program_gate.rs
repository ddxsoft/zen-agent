use std::collections::BTreeSet;

use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    BackendHealth, BackendKind, ExecutionOrigin, PolicyDecision, PolicyDecisionOutcome,
    ProgramSubcommandClass, RiskClass, RuntimeEventKind, SecurityDigest,
    SessionAuthorityRestriction, ToolRuntimeContractKind, ToolRuntimeOutcome,
};

use crate::{
    app::{
        core_types::{
            PolicyToolApprovalOutcome, RegisteredToolCallAppOutcome, ScopedProcessApprovalRequest,
            ToolCallExecutionOutcome,
        },
        fixed_program_admission::{
            fixed_program_display_command, match_subcommand_for_program, prepare_fixed_program,
            resolve_write_lock_key, scan_denied_flags, validate_model_argv,
            FixedProgramBuildContext, FixedProgramContinuationBinding, FixedProgramInput,
            PreparedFixedProgram, FIXED_PROGRAM_TOOL_NAME,
        },
        program_run_recovery::{
            enforce_write_repeat_reason, evaluate_recovery_guard, ProgramWriteScope,
            RecoveryGuardOutcome,
        },
        scoped_approval_handoff::{
            ScopedApprovalAdmission, ScopedApprovalHandoff, ScopedApprovalHandoffInput,
        },
    },
    session::api::TrustedIngressContext,
    session::cancellation::TurnExecutionContext,
    task::workflow::tool_calls::ParsedToolPrompt,
};

use super::ToolService;

/// Immutable G2 facts captured at admission time and bound into the
/// `approval.trust.auto_approved` audit event.
struct TrustedSessionGateContext {
    program_id: String,
    registry_digest: SecurityDigest,
    executable_sha256: SecurityDigest,
    trusted_session_eligible: bool,
    classification: ProgramSubcommandClass,
    tool_name: String,
    subcommand: String,
    intent_id: String,
    execution_plan_digest: SecurityDigest,
    execution_id: String,
    risk_classes: BTreeSet<RiskClass>,
}

/// Computes the `run_approval_digest` for a trusted-session auto-approval.
///
/// The digest is domain separated (`zen-agent/trusted-session-run-approval/v1`)
/// and binds the trust identity to the exact program, intent, plan, execution,
/// and approval request. It never reuses a tool-input digest domain.
fn trusted_session_run_approval_digest(
    trust_id: &str,
    gate: &TrustedSessionGateContext,
    request_id: &str,
) -> Result<SecurityDigest> {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/trusted-session-run-approval/v1\0");
    for part in [
        trust_id,
        gate.program_id.as_str(),
        gate.intent_id.as_str(),
        gate.execution_plan_digest.as_str(),
        gate.execution_id.as_str(),
        request_id,
    ] {
        hasher.update(part.as_bytes());
        hasher.update(b"\0");
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
}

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
        anyhow::ensure!(
            matches!(
                origin,
                zen_agent_domain::ExecutionOrigin::LocalInteractive
                    | zen_agent_domain::ExecutionOrigin::Acp
            ) && reg.allowed_origins.contains(&origin),
            "program.origin_denied"
        );
        validate_model_argv(&input.argv)?;
        scan_denied_flags(&reg.denied_flags, &input.argv)?;
        let (matched_subcommand, matched_classification) =
            match_subcommand_for_program(reg, &input.argv)?;
        if matched_classification == ProgramSubcommandClass::Write
            && self.deps.program_run_store.is_none()
        {
            return Err(anyhow!("program.run_store_unavailable"));
        }
        if matched_classification == ProgramSubcommandClass::Write
            && crate::app::action_link::enabled(reg)
            && input.idempotency_key.is_some()
        {
            return Err(anyhow!("program.idempotency_key_denied"));
        }
        // Crash-recovery guard: evaluated *before* `prepare_fixed_program` and the
        // write guards so an unresolved prior run produces `program.reconcile_required`
        // (not a repeat-reason or in-flight error), never creates an approvable
        // request, and binds `prior.intent_id` into the approval card, persisted
        // `normalized_input_json`, and `normalized_action_digest` for recovery runs.
        // `recovery_of` is bound here from the durable ledger only; the model cannot
        // supply it.
        let recovery = match self.deps.program_run_store.as_deref() {
            Some(store) => {
                evaluate_recovery_guard(
                    store,
                    reg,
                    &session.workspace_id,
                    &session.session_id.0.to_string(),
                    &matched_subcommand,
                    matched_classification,
                    input.intent_id.as_deref(),
                )
                .await?
            }
            None => RecoveryGuardOutcome::Allowed {
                prior_unknown: None,
            },
        };
        match &recovery {
            RecoveryGuardOutcome::Blocked { prior, next_read } => {
                self.emit_program_reconcile_required(
                    &session.session_id,
                    prior,
                    next_read.as_deref(),
                    &matched_subcommand,
                    matched_classification,
                )
                .await?;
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
            RecoveryGuardOutcome::Allowed { .. } | RecoveryGuardOutcome::Recovery { .. } => {}
        }
        let intent_id_override = match &recovery {
            RecoveryGuardOutcome::Recovery {
                resolved_intent_id, ..
            } => Some(resolved_intent_id.clone()),
            _ => None,
        };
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
                intent_id_override,
                recovery_of: recovery.recovery_of().map(str::to_owned),
            },
        )?;
        let write_lock_key = resolve_write_lock_key(reg, &input.argv);
        self.enforce_fixed_program_write_guards(
            &session,
            &reg.id,
            &prepared,
            &write_lock_key,
            reg.max_concurrent_writes,
        )
        .await?;
        let execution_summary_override = build_fixed_program_approval_summary(
            reg,
            &snapshot.registry_digest,
            &prepared,
            recovery.prior_unknown(),
            recovery.recovery_of(),
        )?;
        // Facts the `trusted_session` G2 gate must bind into its audit event.
        // Captured before `prepared` is partially moved into the handoff input.
        let trust_gate = TrustedSessionGateContext {
            program_id: reg.id.clone(),
            registry_digest: snapshot.registry_digest.clone(),
            executable_sha256: reg.executable_sha256.clone(),
            trusted_session_eligible: reg.trusted_session_eligible,
            classification: prepared.classification,
            tool_name: prepared.plan.tool_name().to_owned(),
            subcommand: prepared.subcommand.clone(),
            intent_id: prepared.intent_id.clone(),
            execution_plan_digest: prepared.plan.execution_plan_digest().clone(),
            execution_id: prepared.plan.execution_id().to_string(),
            risk_classes: prepared.plan.risk().classes().clone(),
        };
        let (reusable_candidate, reusable_coverage) =
            if origin == zen_agent_domain::ExecutionOrigin::LocalInteractive
                && ingress.allows_reusable()
            {
                (prepared.reusable_candidate, prepared.reusable_coverage)
            } else {
                (None, None)
            };
        let action_identity = if crate::app::action_link::enabled(reg)
            && matched_classification == ProgramSubcommandClass::Write
        {
            Some(crate::app::action_link::build_identity(
                reg,
                &session.authorization_root,
                &session.session_id.0.to_string(),
                &prepared.intent_id,
                prepared.plan.normalized_action_digest().as_str(),
                recovery.recovery_of(),
            )?)
        } else {
            None
        };
        // The real `ApprovalRequest` is always created first. Only a request that
        // actually reaches the manual waiting state may be auto-approved by an
        // active `trusted_session` grant.
        let admission = Box::pin(handoff.admit(ScopedApprovalHandoffInput {
            ingress: ingress.clone(),
            plan: prepared.plan,
            exec: prepared.exec,
            staging_spec: None,
            turn_id: task.turn_id.clone(),
            tool_call_id: tool_prompt
                .provider_tool_call_id
                .clone()
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            // Persist the normalized input: it carries the server-resolved
            // `intent_id` so recovery never has to re-derive it.
            input_json: prepared.normalized_input_json,
            completion_mode: completion_mode.to_owned(),
            sandbox_profile_name: sandbox_profile_name.to_owned(),
            estimated_tool_units,
            execution_summary_override: Some(execution_summary_override),
            reusable_candidate,
            reusable_coverage,
            now: OffsetDateTime::now_utc(),
        }))
        .await?;
        if let (Some(identity), ScopedApprovalAdmission::Waiting(snapshot)) =
            (&action_identity, &admission)
        {
            crate::app::action_link::write_pending(reg, &snapshot.request_id, identity)?;
        }
        Box::pin(self.apply_trusted_session_gate(
            handoff,
            &session,
            origin,
            restriction,
            ingress,
            trust_gate,
            admission,
        ))
        .await
    }

    /// Applies the `v0.28.0` G2 `trusted_session` read gate to a waiting
    /// `FixedProgram` approval.
    ///
    /// Preconditions: the `admit` call above already proved no reusable
    /// `Session` grant covers this call (otherwise it would have returned
    /// [`ScopedApprovalAdmission::Reusable`] and never reached here), and only a
    /// `read` classification may consult the trust store at all. Every failed
    /// precondition returns the untouched waiting snapshot, so behavior stays
    /// exactly the manual `Once` path.
    ///
    /// Once eligible, the real `ApprovalRequest` created by `admit` is approved
    /// with [`zen_agent_domain::ApprovalScope::Once`]; the trust path can never
    /// mint a reusable scope. The `approval.trust.auto_approved` audit event is
    /// appended **before** the continuation is issued: if that append fails the
    /// request is left pending for a human and no capability is handed out.
    #[allow(clippy::too_many_arguments)]
    async fn apply_trusted_session_gate(
        &self,
        handoff: &ScopedApprovalHandoff,
        session: &zen_agent_domain::SessionRecord,
        origin: ExecutionOrigin,
        restriction: SessionAuthorityRestriction,
        ingress: TrustedIngressContext,
        gate: TrustedSessionGateContext,
        admission: ScopedApprovalAdmission,
    ) -> Result<ScopedApprovalAdmission> {
        let ScopedApprovalAdmission::Waiting(snapshot) = admission else {
            return Ok(admission);
        };
        // red line: `write` never consults the trust store.
        if gate.classification != ProgramSubcommandClass::Read {
            return Ok(ScopedApprovalAdmission::Waiting(snapshot));
        }
        let workspace_id = session.workspace_id.clone();
        let session_id = session.session_id.0.to_string();
        // A trust-store outage fails closed into the manual path: trust is an
        // optimization, never a failure mode for ordinary approval.
        let grant = match self
            .deps
            .program_session_trust
            .resolve_active_grant(&workspace_id, &session_id)
            .await
        {
            Ok(Some(grant)) => grant,
            Ok(None) | Err(_) => return Ok(ScopedApprovalAdmission::Waiting(snapshot)),
        };
        if !grant.covers_target(&workspace_id, &session_id) {
            return Ok(ScopedApprovalAdmission::Waiting(snapshot));
        }
        let now = OffsetDateTime::now_utc();
        if zen_agent_domain::validate_fixed_program_trusted_session_eligibility(
            &grant,
            origin,
            gate.trusted_session_eligible,
            &gate.risk_classes,
            &self.deps.trust_runtime_epoch,
            &self.deps.trust_policy_revision,
            now,
        )
        .is_err()
        {
            return Ok(ScopedApprovalAdmission::Waiting(snapshot));
        }
        // TOCTOU guard: re-resolve and re-validate with a fresh clock immediately
        // before the authority decision, so a grant revoked, expired, or rotated
        // between the pre-check and here can never be auto-approved.
        let now = OffsetDateTime::now_utc();
        let grant = match self
            .deps
            .program_session_trust
            .resolve_active_grant(&workspace_id, &session_id)
            .await
        {
            Ok(Some(grant)) => grant,
            Ok(None) | Err(_) => return Ok(ScopedApprovalAdmission::Waiting(snapshot)),
        };
        if !grant.covers_target(&workspace_id, &session_id) {
            return Ok(ScopedApprovalAdmission::Waiting(snapshot));
        }
        if zen_agent_domain::validate_fixed_program_trusted_session_eligibility(
            &grant,
            origin,
            gate.trusted_session_eligible,
            &gate.risk_classes,
            &self.deps.trust_runtime_epoch,
            &self.deps.trust_policy_revision,
            now,
        )
        .is_err()
        {
            return Ok(ScopedApprovalAdmission::Waiting(snapshot));
        }
        // The approval and the run are bound by a digest over the trust
        // identity, the program, the intent, and the plan. No argv, secret, or
        // program output is ever recorded here.
        let Ok(run_approval_digest) =
            trusted_session_run_approval_digest(&grant.trust_id, &gate, &snapshot.request_id)
        else {
            return Ok(ScopedApprovalAdmission::Waiting(snapshot));
        };
        let payload = serde_json::json!({
            "source": "trusted_session",
            "trust_id": grant.trust_id.as_str(),
            "program_registry_digest": gate.registry_digest.as_str(),
            "executable_sha256": gate.executable_sha256.as_str(),
            "trust_policy_revision": grant.trust_policy_revision.as_str(),
            "runtime_epoch": grant.runtime_epoch.as_str(),
            "intent_id": gate.intent_id.as_str(),
            "run_approval_digest": run_approval_digest.as_str(),
            "program_id": gate.program_id.as_str(),
            "tool": gate.tool_name.as_str(),
            "subcommand": gate.subcommand.as_str(),
            "classification": gate.classification.as_str(),
            "risk_classes": gate
                .risk_classes
                .iter()
                .map(|risk| risk.as_str())
                .collect::<Vec<_>>(),
            "execution_id": gate.execution_id.as_str(),
            "workspace_id": workspace_id.as_str(),
            "session_id": session_id.as_str(),
            "request_id": snapshot.request_id.as_str(),
        })
        .to_string();
        let note = format!("trusted_session auto-approved: trust_id={}", grant.trust_id);
        let trust_binding = zen_agent_domain::TrustedSessionApprovalBinding {
            trust_id: grant.trust_id.clone(),
            trust_policy_revision: grant.trust_policy_revision.clone(),
            runtime_epoch: grant.runtime_epoch.clone(),
            program_registry_digest: gate.registry_digest.clone(),
            executable_sha256: gate.executable_sha256.clone(),
            run_approval_digest: run_approval_digest.clone(),
        };
        // 1. Persist the real authority decision first. If the decision cannot be
        //    recorded the request stays pending and the manual path takes over.
        if handoff
            .auto_approve_once(
                &snapshot.request_id,
                ingress,
                restriction,
                note,
                now,
                trust_binding,
            )
            .await
            .is_err()
        {
            return Ok(ScopedApprovalAdmission::Waiting(snapshot));
        }
        // 2. Audit the real approval before any continuation is issued.
        let mut next_sequence_no = 0i64;
        if self
            .deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ApprovalTrustAutoApproved,
                payload,
            )
            .await
            .is_err()
        {
            // No audit means no execution: withdraw the approval and retire its
            // continuation, then reject the call. Returning a waiting card here
            // would park the task on a request that can no longer be approved.
            handoff
                .withdraw_trust_auto_approval(
                    &snapshot.request_id,
                    "approval.trust.audit_unavailable",
                    OffsetDateTime::now_utc(),
                )
                .await;
            return Err(anyhow!("approval.trust.audit_unavailable"));
        }
        // 3. Issue the continuation. A resume failure is retracted the same way
        //    instead of hard-failing the tool call.
        let resume_now = OffsetDateTime::now_utc();
        match handoff
            .resume_registered(&snapshot.request_id, resume_now)
            .await
        {
            Ok(continuation) => Ok(ScopedApprovalAdmission::Reusable(continuation)),
            Err(_) => {
                handoff
                    .withdraw_trust_auto_approval(
                        &snapshot.request_id,
                        "approval.trust.continuation_unavailable",
                        resume_now,
                    )
                    .await;
                // Fail closed with an explicit rejection instead of waiting on a
                // request that has been withdrawn.
                Err(anyhow!("approval.trust.continuation_unavailable"))
            }
        }
    }

    /// Emits the `program.reconcile.required` audit event for a blocked write.
    ///
    /// The payload carries the prior run identity and the configured reconcile
    /// hint so an operator (and Task 13's recovery flow) can reconcile without
    /// guessing. It deliberately carries no argv, stdout, or secret material.
    pub(crate) async fn emit_program_reconcile_required(
        &self,
        session_id: &zen_agent_domain::SessionId,
        prior: &zen_agent_domain::ProgramRunRecord,
        next_read: Option<&str>,
        subcommand: &str,
        classification: ProgramSubcommandClass,
    ) -> Result<()> {
        let payload = serde_json::json!({
            "prior_run_id": prior.run_id,
            "prior_intent_id": prior.intent_id,
            "prior_started_at": prior.started_at,
            "program_id": prior.program_id,
            "subcommand": subcommand,
            "classification": classification.as_str(),
            "next_read": next_read,
        })
        .to_string();
        let mut next_sequence_no = 0i64;
        self.deps
            .journal
            .append(
                session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ProgramReconcileRequired,
                payload,
            )
            .await?;
        Ok(())
    }

    /// Write-only admission guards.
    ///
    /// A `write` is rejected while a conflicting write for the same
    /// `(workspace, session, program)` skeleton is in flight (same resource
    /// key, a global `"*"` lock, or the `max_concurrent_writes` ceiling), and a
    /// `write` whose model argv digest already succeeded in this scope requires
    /// an explicit `repeat_reason`. `read` never reaches either guard.
    ///
    /// `program_id` must be the resolved registry id (`reg.id`), not the raw
    /// input `program_id`, so the lock key and ledger scope always name the
    /// same program registration the admission resolved.
    async fn enforce_fixed_program_write_guards(
        &self,
        session: &zen_agent_domain::SessionRecord,
        program_id: &str,
        prepared: &PreparedFixedProgram,
        write_lock_key: &str,
        max_concurrent_writes: u32,
    ) -> Result<()> {
        if prepared.classification != ProgramSubcommandClass::Write {
            return Ok(());
        }
        let session_id = session.session_id.0.to_string();
        self.deps.program_write_locks.ensure_scoped_available(
            &session.workspace_id,
            &session_id,
            program_id,
            write_lock_key,
            max_concurrent_writes.max(1) as usize,
        )?;
        let store = self
            .deps
            .program_run_store
            .as_deref()
            .ok_or_else(|| anyhow!("program.run_store_unavailable"))?;
        // Duplicate detection deliberately uses the model argv digest, not the
        // approval binding digest: a server-injected `--idempotency-key` must not
        // be able to disguise a repeated write.
        enforce_write_repeat_reason(
            store,
            ProgramWriteScope {
                workspace_id: &session.workspace_id,
                session_id: &session_id,
                program_id,
                argv_digest: &prepared.model_argv_digest,
            },
            prepared.classification,
            prepared.repeat_reason.as_deref(),
        )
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
    prepared: &PreparedFixedProgram,
    prior_unknown: Option<&zen_agent_domain::ProgramRunRecord>,
    recovery_of: Option<&str>,
) -> Result<zen_agent_domain::RedactedApprovalSummary> {
    use zen_agent_domain::{
        MountAccess, ProgramSubcommandClass, RedactedApprovalSummary,
        MAX_APPROVAL_SUMMARY_FIELD_BYTES,
    };

    let plan = &prepared.plan;
    let exec = &prepared.exec;
    let subcommand = prepared.subcommand.as_str();
    let classification = prepared.classification;
    let binding = FixedProgramContinuationBinding::from_prepared(prepared);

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
    let display_argv = crate::app::fixed_program_admission::redact_fixed_program_argv_for_display(
        exec.argv(),
        prepared.idempotency_key_prefix.as_deref(),
    );
    let mut preview_argv: Vec<String> = display_argv
        .iter()
        .map(|arg| truncate_summary_text(arg, 256))
        .collect();
    let repeat_reason_present = prepared
        .repeat_reason
        .as_deref()
        .is_some_and(|reason| !reason.trim().is_empty());
    let prior_unknown_run_id =
        prior_unknown.map(|prior| truncate_summary_text(&prior.run_id, 128));
    let prior_unknown_started_at =
        prior_unknown.map(|prior| truncate_summary_text(&prior.started_at, 64));
    let recovery_of = recovery_of.map(|run_id| truncate_summary_text(run_id, 128));
    let reconcile_required =
        prior_unknown.is_some() && classification == ProgramSubcommandClass::Read;
    let mut display_name = truncate_summary_text(&program.display_name, 128);
    let mut subcommand_preview = truncate_summary_text(subcommand, 128);
    let mut cwd_preview = truncate_summary_text(&cwd, 256);
    let mut network_preview = truncate_summary_text(&network, 256);
    let mut env_preview = env_names.clone();
    let mut secret_preview = secret_names.clone();

    let build_arg_json = |argv: &[String],
                          display_name: &str,
                          subcommand: &str,
                          cwd: &str,
                          env_names: &[String],
                          secret_names: &[String],
                          network: &str| {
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
            "intent_id": binding.intent_id,
            "argv_digest": binding.argv_digest.as_str(),
            "recovery_of": recovery_of.as_deref(),
            "prior_unknown_run_id": prior_unknown_run_id.as_deref(),
            "prior_unknown_started_at": prior_unknown_started_at.as_deref(),
            "idempotency_key_prefix": prepared.idempotency_key_prefix.as_deref(),
            "reconcile_required": reconcile_required,
            "argv": argv,
            "cwd": cwd,
            "env_names": env_names,
            "secret_names": secret_names,
            "network": network,
            "isolation": "host native, no network namespace",
            "timeout_secs": timeout_secs,
            "repeat_reason_present": repeat_reason_present,
            "registry_digest": registry_digest.as_str(),
        })
        .to_string()
    };

    let mut argument_shape_json = build_arg_json(
        &preview_argv,
        &display_name,
        &subcommand_preview,
        &cwd_preview,
        &env_preview,
        &secret_preview,
        &network_preview,
    );
    while argument_shape_json.len() > MAX_APPROVAL_SUMMARY_FIELD_BYTES && preview_argv.len() > 1 {
        preview_argv.pop();
        let mut trimmed = preview_argv.clone();
        trimmed.push("[truncated]".to_owned());
        argument_shape_json = build_arg_json(
            &trimmed,
            &display_name,
            &subcommand_preview,
            &cwd_preview,
            &env_preview,
            &secret_preview,
            &network_preview,
        );
    }
    if argument_shape_json.len() > MAX_APPROVAL_SUMMARY_FIELD_BYTES {
        display_name = truncate_summary_text(&display_name, 48);
        subcommand_preview = truncate_summary_text(&subcommand_preview, 64);
        cwd_preview = truncate_summary_text(&cwd_preview, 64);
        network_preview = truncate_summary_text(&network_preview, 64);
        preview_argv = preview_argv
            .into_iter()
            .take(1)
            .map(|first| truncate_summary_text(&first, 64))
            .collect();
        for cap in [16usize, 8, 4, 2, 0] {
            env_preview = trim_string_list_for_budget(&env_names, cap, 48);
            secret_preview = trim_string_list_for_budget(&secret_names, cap, 48);
            argument_shape_json = build_arg_json(
                &preview_argv,
                &display_name,
                &subcommand_preview,
                &cwd_preview,
                &env_preview,
                &secret_preview,
                &network_preview,
            );
            if argument_shape_json.len() <= MAX_APPROVAL_SUMMARY_FIELD_BYTES {
                break;
            }
        }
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
    let network_json = serde_json::json!({
        "mode": truncate_summary_text(&network, 1024),
    })
    .to_string();
    let resources = plan.resources();
    let resource_json = serde_json::json!({
        "cpu_millis": resources.cpu_millis(),
        "memory_bytes": resources.memory_bytes(),
        "pids": resources.pids(),
        "wall_clock_ms": resources.wall_clock_ms(),
    })
    .to_string();
    let mut env_names_field = env_names.clone();
    let mut secret_names_field = secret_names.clone();
    let mut environment_names_json = serde_json::json!({
        "variable_names": env_names_field,
        "secret_references": secret_names_field,
    })
    .to_string();
    if environment_names_json.len() > MAX_APPROVAL_SUMMARY_FIELD_BYTES {
        for cap in [32usize, 16, 8, 4, 0] {
            env_names_field = trim_string_list_for_budget(&env_names, cap, 64);
            secret_names_field = trim_string_list_for_budget(&secret_names, cap, 64);
            environment_names_json = serde_json::json!({
                "variable_names": env_names_field,
                "secret_references": secret_names_field,
            })
            .to_string();
            if environment_names_json.len() <= MAX_APPROVAL_SUMMARY_FIELD_BYTES {
                break;
            }
        }
    }

    RedactedApprovalSummary::new(
        safe_action,
        argument_shape_json,
        mounts_json,
        network_json,
        resource_json,
        environment_names_json,
    )
}

fn trim_string_list_for_budget(
    items: &[String],
    max_items: usize,
    max_item_bytes: usize,
) -> Vec<String> {
    if max_items == 0 || items.is_empty() {
        return Vec::new();
    }
    if items.len() <= max_items {
        return items
            .iter()
            .map(|item| truncate_summary_text(item, max_item_bytes))
            .collect();
    }
    let keep = max_items.saturating_sub(1);
    let mut trimmed: Vec<String> = items
        .iter()
        .take(keep)
        .map(|item| truncate_summary_text(item, max_item_bytes))
        .collect();
    trimmed.push(format!("[+{} more]", items.len().saturating_sub(keep)));
    trimmed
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use zen_agent_adapters::{
        current_host_native_backend, inspect_native_resource_identity,
        native_local_supported_controls, normalize_native_display_path,
    };
    use zen_agent_domain::{
        ApprovalTtlPolicy, BackendGeneration, ExecutionOrigin, ProgramContractSpec, ProgramOutcome,
        ProgramRegistration, ProgramRunRecord, ProgramRunState, ProgramSubcommandClass,
        SandboxAttestation, SecurityDigest, MAX_APPROVAL_SUMMARY_FIELD_BYTES,
    };

    #[test]
    fn fixed_program_approval_summary_bounds_oversized_fields() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&workspace).expect("ws");
        std::fs::create_dir_all(&bin_dir).expect("bin");
        let exe = bin_dir.join(if cfg!(windows) { "anim.exe" } else { "anim" });
        std::fs::write(&exe, b"MZ-test-binary").expect("write exec");

        let backend = current_host_native_backend();
        let sha = inspect_native_resource_identity(&exe, backend)
            .expect("inspect exe")
            .content_digest()
            .expect("digest")
            .clone();
        let attestation = SandboxAttestation::new(
            backend,
            "native-local-v1/test".to_owned(),
            native_local_supported_controls(backend),
            None,
            BackendGeneration::new(1).expect("gen"),
            Vec::new(),
        )
        .expect("attestation");

        let mut env = BTreeMap::new();
        for idx in 0..200 {
            env.insert(format!("VERY_LONG_ENV_VAR_NAME_BOUND_{idx:03}"), "v".to_owned());
        }
        let mut secret_env = BTreeMap::new();
        for idx in 0..100 {
            secret_env.insert(format!("VERY_LONG_SECRET_NAME_{idx:03}"), format!("ref.{idx}"));
        }
        let network: Vec<String> = (0..50)
            .map(|idx| format!("127.0.0.1:{}", 40000 + idx))
            .collect();
        let reg = ProgramRegistration {
            id: "anim".to_owned(),
            display_name: "Animation CLI With Extremely Long Title ".repeat(4),
            executable: normalize_native_display_path(&exe),
            executable_sha256: sha,
            cwd_relative: ".".to_owned(),
            allowed_origins: vec![ExecutionOrigin::LocalInteractive],
            config_dir: None,
            timeout_secs: 30,
            max_output_bytes: 65_536,
            max_stdin_bytes: 4_096,
            max_file_size_bytes: 16 * 1024 * 1024,
            prepend_args: vec![format!("--huge={}", "x".repeat(250))],
            denied_flags: vec!["--token".to_owned()],
            pass_env_allowlist: Vec::new(),
            network,
            read_session_grant_allowed: true,
            env,
            secret_env,
            subcommands: BTreeMap::from([("doctor".to_owned(), ProgramSubcommandClass::Read)]),
            contract: ProgramContractSpec::default(),
            exit_codes: BTreeMap::new(),
            reconcile_subcommand: None,
            recovery_subcommands: Vec::new(),
            supports_idempotency_key: true,
            link_schema_version: None,
            link_fields: BTreeMap::new(),
            async_allowed: false,
            default_wait_secs: None,
            offload_large_output: false,
            output_inline_budget_bytes: 32 * 1024,
            program_output_offload_max_bytes: 16 * 1024 * 1024,
            trusted_session_eligible: false,
            async_wakeup: zen_agent_domain::ProgramAsyncWakeupMode::NotifyOnly,
            max_auto_resume_per_session: zen_agent_domain::DEFAULT_MAX_AUTO_RESUME_PER_SESSION,
            write_lock_scope: zen_agent_domain::ProgramWriteLockScope::Program,
            write_lock_arg_flags: Vec::new(),
            max_concurrent_writes: zen_agent_domain::DEFAULT_MAX_CONCURRENT_WRITES,
            trace_env: zen_agent_domain::ProgramTraceEnvSpec::default(),
            pre_confirm_link: None,
        };
        let registry_digest = SecurityDigest::parse(
            "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        )
        .expect("digest");
        const IDEMPOTENCY_KEY: &str = "sentinel-idempotency-key-0123456789";
        let input_json = serde_json::json!({
            "program_id": "anim",
            "argv": ["doctor", "a".repeat(256), "b".repeat(256)],
            "intent_id": "intent_oversize",
            "idempotency_key": IDEMPOTENCY_KEY,
        })
        .to_string();
        let prepared = prepare_fixed_program(
            &reg,
            &registry_digest,
            &input_json,
            FixedProgramBuildContext {
                workspace_id: "ws-oversize".to_owned(),
                session_id: "11111111-1111-4111-8111-111111111111".to_owned(),
                task_id: "22222222-2222-4222-8222-222222222222".to_owned(),
                authorization_root: workspace,
                origin: ExecutionOrigin::LocalInteractive,
                attestation,
                ttl_policy: ApprovalTtlPolicy::new(600, 3600, 3600).expect("ttl"),
                now: OffsetDateTime::now_utc(),
                read_session_grant_allowed: true,
                intent_id_override: None,
                recovery_of: None,
            },
        )
        .expect("prepare oversize");

        let summary = build_fixed_program_approval_summary(
            &reg,
            &registry_digest,
            &prepared,
            None,
            None,
        )
        .expect("summary must stay under MAX_APPROVAL_SUMMARY_FIELD_BYTES");
        assert!(summary.argument_shape_json.len() <= MAX_APPROVAL_SUMMARY_FIELD_BYTES);
        assert!(summary.network_summary_json.len() <= MAX_APPROVAL_SUMMARY_FIELD_BYTES);
        assert!(summary.environment_names_json.len() <= MAX_APPROVAL_SUMMARY_FIELD_BYTES);
        assert!(
            summary.argument_shape_json.contains("\"intent_id\""),
            "approval summary must bind the run intent id"
        );
        assert!(
            summary.argument_shape_json.contains("\"argv_digest\""),
            "approval summary must bind the continuation argv digest"
        );
        assert!(
            summary
                .argument_shape_json
                .contains("\"idempotency_key_prefix\":\"sentin...\""),
            "approval summary must carry the redacted idempotency_key_prefix: {}",
            summary.argument_shape_json
        );
        assert!(
            !summary.argument_shape_json.contains(IDEMPOTENCY_KEY),
            "approval summary must never contain the full idempotency key"
        );

        let prior = ProgramRunRecord {
            run_id: "run_prior_1".to_owned(),
            workspace_id: "ws-oversize".to_owned(),
            session_id: "11111111-1111-4111-8111-111111111111".to_owned(),
            task_id: "22222222-2222-4222-8222-222222222222".to_owned(),
            program_id: "anim".to_owned(),
            registry_digest: registry_digest.clone(),
            subcommand: "shot generate".to_owned(),
            classification: ProgramSubcommandClass::Write,
            argv_json: "[\"shot\",\"generate\"]".to_owned(),
            argv_digest: zen_agent_domain::canonical_argv_digest(&[
                "shot".to_owned(),
                "generate".to_owned(),
            ]),
            intent_id: "intent_original".to_owned(),
            recovery_of: None,
            state: ProgramRunState::Finished,
            outcome: Some(ProgramOutcome::OutcomeUnknown),
            exit_code: Some(8),
            elapsed_ms: Some(10),
            link_json: None,
            handle_id: None,
            artifact_refs_json: None,
            started_at: "2026-12-14T00:00:00Z".to_owned(),
            finished_at: Some("2026-12-14T00:00:01Z".to_owned()),
        };
        let with_prior = build_fixed_program_approval_summary(
            &reg,
            &registry_digest,
            &prepared,
            Some(&prior),
            Some("run_prior_1"),
        )
        .expect("summary with prior context");
        assert!(
            with_prior
                .argument_shape_json
                .contains("\"prior_unknown_run_id\":\"run_prior_1\""),
            "approval summary must carry the unresolved prior run: {}",
            with_prior.argument_shape_json
        );
        assert!(
            with_prior
                .argument_shape_json
                .contains("\"prior_unknown_started_at\":\"2026-12-14T00:00:00Z\""),
            "approval summary must carry the prior start time"
        );
        assert!(
            with_prior
                .argument_shape_json
                .contains("\"recovery_of\":\"run_prior_1\""),
            "approval summary must carry the server-bound recovery_of"
        );
        assert!(
            with_prior
                .argument_shape_json
                .contains("\"reconcile_required\":true"),
            "a read approval while a prior write is unresolved must flag reconcile_required"
        );
        assert!(with_prior.argument_shape_json.len() <= MAX_APPROVAL_SUMMARY_FIELD_BYTES);
    }
}
