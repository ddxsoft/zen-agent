//! Single v0.20 product handoff into the scoped approval authority.
//!
//! This module is intentionally crate-private. Protocol DTOs must not be able
//! to manufacture an origin, execution backend, risk assessment, plan digest,
//! or reusable authority candidate.

use std::{collections::BTreeSet, fmt, sync::Arc};

use anyhow::{anyhow, bail, ensure, Result};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    canonical_json_digest, ApprovalMode, ApprovalPresentationV1, ApprovalRequestLifecycle,
    ApprovalRequiredPayload, ApprovalScope, ApprovalTtlPolicy, BackendKind,
    ContinuationFencingState, EphemeralStagingSpec, ExecutionAuditState, ExecutionEffectKind,
    ExecutionOrigin, GrantCoverage, GrantCoverageRequest, GrantScope, PersistedScopedContinuation,
    RiskClass, SandboxExecRequest, SandboxExecutionPlan, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SessionAuthorityRestriction, SessionId,
    StructuredApprovalContinuation, TaskId, UserId,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, CreateScopedApprovalOutcome,
    DecideScopedApprovalCommand, DecideScopedApprovalOutcome, ExecutionAuthority,
    PendingBrokeredOutputBinding, ReusableGrantOutcome, ReusableGrantQuery,
    TransitionScopedRequestCommand, TransitionScopedRequestOutcome,
};

pub(crate) use zen_agent_runtime_query::scoped_approval_state_label as lifecycle_label;

use crate::sandbox_execution::{
    brokered_output_tool_descriptor_digest, BrokeredOutputApplyRequest,
    PreparedBrokeredOutputApproval, BROKERED_OUTPUT_POLICY_REVISION, BROKERED_OUTPUT_TOOL_NAME,
};
use crate::{
    session::api::TrustedIngressContext,
    task::snapshot::{ApprovalRequestSnapshot, SandboxApprovalProtocolSnapshot},
};

const REQUEST_ID_NAMESPACE: Uuid = Uuid::from_u128(0xb3290c8e_4dfa_5d33_9a93_26c6703473fa);
#[cfg_attr(not(test), allow(dead_code))]
const OUTPUT_REQUEST_ID_NAMESPACE: Uuid = Uuid::from_u128(0xa3ad38e1_4a18_5250_a597_f2a32828d5b1);
const OUTPUT_TOOL_CALL_ID_NAMESPACE: Uuid = Uuid::from_u128(0x5945379e_0ffd_5c2a_b2b9_03f693a7a45c);

pub(crate) fn output_approval_tool_call_id(
    process_tool_call_id: &str,
    source_execution_id: &zen_agent_domain::ExecutionIdentity,
) -> String {
    let material = format!("v1\n{process_tool_call_id}\n{source_execution_id}");
    Uuid::new_v5(&OUTPUT_TOOL_CALL_ID_NAMESPACE, material.as_bytes()).to_string()
}

#[derive(Clone)]
pub(crate) struct ScopedApprovalHandoff {
    authority: Arc<dyn ApprovalAuthorityStorePort>,
    ttl_policy: ApprovalTtlPolicy,
    #[cfg(test)]
    test_fault: ScopedApprovalHandoffTestFault,
}

/// Deterministic failure injection for the `trusted_session` transactional
/// paths. Only compiled in tests, so production has no failure switch.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ScopedApprovalHandoffTestFault {
    #[default]
    None,
    DecideFails,
    ResumeFails,
    /// Simulates the withdrawal's `Approved -> Stale/Expired/Orphaned`
    /// transition failing, so the continuation retirement fallback is covered.
    WithdrawTransitionFails,
}

impl fmt::Debug for ScopedApprovalHandoff {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ScopedApprovalHandoff")
            .field("authority", &"[OPAQUE]")
            .field("ttl_policy", &self.ttl_policy)
            .finish()
    }
}

#[derive(Clone)]
pub(crate) struct ScopedApprovalHandoffInput {
    pub ingress: TrustedIngressContext,
    pub plan: Arc<SandboxExecutionPlan>,
    pub exec: SandboxExecRequest,
    pub staging_spec: Option<EphemeralStagingSpec>,
    pub turn_id: String,
    pub tool_call_id: String,
    pub input_json: String,
    pub completion_mode: String,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub execution_summary_override: Option<zen_agent_domain::RedactedApprovalSummary>,
    pub reusable_candidate: Option<GrantScope>,
    pub reusable_coverage: Option<GrantCoverageRequest>,
    pub now: OffsetDateTime,
}

pub(crate) enum ScopedApprovalAdmission {
    Reusable(PreparedSandboxContinuation),
    Waiting(ScopedApprovalRequestSnapshot),
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct ScopedOutputApprovalHandoffInput {
    pub ingress: TrustedIngressContext,
    pub prepared: PreparedBrokeredOutputApproval,
    pub turn_id: String,
    pub tool_call_id: String,
    pub provider_tool_call_id: Option<String>,
    pub completion_mode: String,
    pub now: OffsetDateTime,
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum ScopedOutputApprovalAdmission {
    Authorized(BrokeredOutputApplyRequest),
    Waiting(ScopedApprovalRequestSnapshot),
}

/// Capability-bearing continuation. It deliberately has no serialization
/// implementation and never exposes the plan or authority as protocol data.
#[derive(Clone)]
pub(crate) struct PreparedSandboxContinuation {
    plan: Arc<SandboxExecutionPlan>,
    exec: SandboxExecRequest,
    _staging: Option<Arc<crate::app::opaque_shell_admission::EphemeralStagingGuard>>,
    authority: ExecutionAuthority,
    reusable_coverage: Option<GrantCoverageRequest>,
    input_json: String,
    completion_mode: String,
    sandbox_profile_name: String,
    estimated_tool_units: u32,
}

impl fmt::Debug for PreparedSandboxContinuation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PreparedSandboxContinuation")
            .field("execution_id", self.plan.execution_id())
            .field("execution_plan_digest", self.plan.execution_plan_digest())
            .field("authority", &"[OPAQUE]")
            .field(
                "reusable_coverage",
                &self.reusable_coverage.as_ref().map(|_| "[OPAQUE]"),
            )
            .finish()
    }
}

impl PreparedSandboxContinuation {
    pub(crate) fn plan(&self) -> &Arc<SandboxExecutionPlan> {
        &self.plan
    }

    pub(crate) fn authority(&self) -> &ExecutionAuthority {
        &self.authority
    }

    pub(crate) fn reusable_coverage(&self) -> Option<&GrantCoverageRequest> {
        self.reusable_coverage.as_ref()
    }

    pub(crate) fn exec(&self) -> &SandboxExecRequest {
        &self.exec
    }

    pub(crate) fn input_json(&self) -> &str {
        &self.input_json
    }

    pub(crate) fn completion_mode(&self) -> &str {
        &self.completion_mode
    }

    pub(crate) fn sandbox_profile_name(&self) -> &str {
        &self.sandbox_profile_name
    }

    pub(crate) const fn estimated_tool_units(&self) -> u32 {
        self.estimated_tool_units
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScopedApprovalRequestSnapshot {
    pub request_id: String,
    pub task_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
    pub state: String,
    pub requested_scope: ApprovalScope,
    pub legal_scopes: BTreeSet<ApprovalScope>,
    pub safe_action: String,
    pub execution_plan_digest: String,
    pub reason_codes: BTreeSet<String>,
}

impl ScopedApprovalHandoff {
    pub(crate) fn authority_handle(&self) -> Arc<dyn ApprovalAuthorityStorePort> {
        self.authority.clone()
    }

    pub(crate) fn new(
        authority: Arc<dyn ApprovalAuthorityStorePort>,
        ttl_policy: ApprovalTtlPolicy,
    ) -> Self {
        Self {
            authority,
            ttl_policy,
            #[cfg(test)]
            test_fault: ScopedApprovalHandoffTestFault::None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_test_fault(mut self, fault: ScopedApprovalHandoffTestFault) -> Self {
        self.test_fault = fault;
        self
    }

    pub(crate) fn ttl_policy(&self) -> &ApprovalTtlPolicy {
        &self.ttl_policy
    }

    pub(crate) async fn current_breaker_epoch(&self) -> Result<u64> {
        Ok(self.authority.load_effect_admission().await?.epoch)
    }
    pub(crate) async fn effect_gate_ready(&self) -> Result<bool> {
        let state = self.authority.load_effect_admission().await?;
        Ok(state.health == zen_agent_domain::AuditBreakerHealth::Closed
            && state.unresolved_incidents == 0)
    }

    pub(crate) async fn admit(
        &self,
        input: ScopedApprovalHandoffInput,
    ) -> Result<ScopedApprovalAdmission> {
        let request_id = deterministic_request_id(&input).to_string();
        let result = self.admit_inner(input).await;
        if result.is_err() {
            let _ = self.discard_registered(&request_id).await;
        }
        result
    }

    async fn admit_inner(
        &self,
        input: ScopedApprovalHandoffInput,
    ) -> Result<ScopedApprovalAdmission> {
        let origin = validate_server_facts(&input)?;
        let request_id = deterministic_request_id(&input);

        if let Some(existing) = self.authority.get_scoped_request(&request_id).await? {
            if !same_recomputed_binding(&existing, &input, origin)? {
                mark_stale_if_possible(self.authority.as_ref(), &existing, input.now).await?;
                bail!("approval.request.stale_recomputed_facts");
            }
            return self.resume_existing(existing, input).await;
        }

        let (candidate, coverage) = effective_reusable_candidate(&input, origin)?;
        if let (Some(candidate), Some(coverage)) = (candidate, coverage) {
            match self
                .authority
                .find_reusable_grant(ReusableGrantQuery {
                    grant_scope_digest: candidate.grant_scope_digest().clone(),
                    coverage: (*coverage).clone(),
                    ttl_policy: self.ttl_policy.clone(),
                    now: input.now,
                })
                .await?
            {
                ReusableGrantOutcome::Covered(grant) => {
                    let staging_guard = input
                        .staging_spec
                        .as_ref()
                        .map(crate::app::opaque_shell_admission::rebuild_opaque_shell_staging)
                        .transpose()?
                        .map(Arc::new);
                    return Ok(ScopedApprovalAdmission::Reusable(
                        PreparedSandboxContinuation {
                            plan: input.plan.clone(),
                            exec: input.exec.clone(),
                            _staging: staging_guard,
                            authority: ExecutionAuthority::Reusable {
                                request_id: grant.source_request_id,
                                grant_id: grant.grant_id,
                            },
                            reusable_coverage: Some((*coverage).clone()),
                            input_json: input.input_json.clone(),
                            completion_mode: input.completion_mode.clone(),
                            sandbox_profile_name: input.sandbox_profile_name.clone(),
                            estimated_tool_units: input.estimated_tool_units,
                        },
                    ));
                }
                ReusableGrantOutcome::NotFound
                | ReusableGrantOutcome::Expired
                | ReusableGrantOutcome::Revoked
                | ReusableGrantOutcome::DigestMismatch
                | ReusableGrantOutcome::StructuredScopeMismatch
                | ReusableGrantOutcome::AuthorityWidening => {}
            }
        }

        let legal_scopes = if let Some(matched) = candidate.as_ref() {
            BTreeSet::from([ApprovalScope::Once, matched.scope()])
        } else {
            BTreeSet::from([ApprovalScope::Once])
        };
        let expires_at =
            input.now + Duration::seconds(self.ttl_policy.request_ttl_seconds() as i64);
        let request = ScopedApprovalRequestRecord {
            trust_binding: None,
            request_id,
            requested_execution_id: input.plan.execution_id().clone(),
            task_id: TaskId(Uuid::parse_str(input.plan.task_id())?),
            session_id: SessionId(Uuid::parse_str(input.plan.session_id())?),
            turn_id: input.turn_id.clone(),
            tool_call_id: input.tool_call_id.clone(),
            origin,
            operator_routing_identity: origin.as_str().to_owned(),
            approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
            target_project_id: None,
            tool_name: input.plan.tool_name().to_owned(),
            tool_descriptor_digest: input.plan.tool_descriptor_digest().clone(),
            risk_classes: input.plan.risk().classes().clone(),
            reason_codes: input.plan.risk().reason_codes().iter().cloned().collect(),
            summary: match input.execution_summary_override.clone() {
                Some(execution_summary) => ApprovalPresentationV1 {
                    schema_revision: 1,
                    execution_summary,
                    reusable_scope_summary: candidate
                        .map(zen_agent_domain::RedactedApprovalSummary::from_reusable_grant)
                        .transpose()?,
                },
                None => ApprovalPresentationV1::from_exact_binding(
                    input.plan.tool_name(),
                    input.plan.execution_plan_digest(),
                    candidate,
                )?,
            },
            backend: input.plan.backend(),
            execution_plan_digest: input.plan.execution_plan_digest().clone(),
            candidate_grant_scope_digest: candidate.map(|grant| grant.grant_scope_digest().clone()),
            candidate_grant_scope_json: candidate
                .map(GrantScope::to_persistence_json)
                .transpose()?,
            requested_scope: ApprovalScope::Once,
            legal_scopes,
            effective_scope: None,
            policy_revision: input.plan.policy_revision().to_owned(),
            state: ApprovalRequestLifecycle::Pending,
            expires_at,
            decision_actor: None,
            decision_note: None,
            created_at: input.now,
            updated_at: input.now,
        };
        let expected_breaker_epoch = self.current_breaker_epoch().await?;
        let persisted = build_persisted_scoped_continuation(
            &request,
            &input,
            coverage,
            expected_breaker_epoch,
        )?;
        match self
            .authority
            .create_scoped_process_request(request, persisted)
            .await?
        {
            CreateScopedApprovalOutcome::Created(record)
            | CreateScopedApprovalOutcome::Duplicate(record) => {
                Ok(ScopedApprovalAdmission::Waiting(scoped_snapshot(&record)))
            }
            CreateScopedApprovalOutcome::Conflict => {
                bail!("approval.request.conflict_recomputed_facts")
            }
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    // Retained only for M0 authority protocol fixtures. Team product routing
    // uses explicit Workspace saves/publication and has no second writeback.
    #[cfg(test)]
    pub(crate) async fn admit_brokered_output(
        &self,
        mut input: ScopedOutputApprovalHandoffInput,
    ) -> Result<ScopedOutputApprovalAdmission> {
        input.prepared.trusted_actor = input.ingress.actor().cloned();
        ensure!(
            input.ingress.origin() == Some(input.prepared.origin),
            "approval.ingress.plan_mismatch"
        );
        ensure!(
            input.prepared.plan.workspace_id() == input.prepared.workspace_id
                && input.prepared.reusable_coverage.workspace_id == input.prepared.workspace_id
                && input.prepared.reusable_coverage.session_id.as_deref()
                    == Some(input.prepared.session_id.as_str()),
            "approval.output.binding_mismatch"
        );
        let request_id = deterministic_output_request_id(&input);
        if let Some(existing) = self.authority.get_scoped_request(&request_id).await? {
            let expected_binding =
                output_binding_for_request(&input, request_id.clone(), existing.expires_at)?;
            let stored_binding = self
                .authority
                .get_pending_output_binding(&request_id)
                .await?;
            if !same_output_binding(&existing, &input)
                || stored_binding.as_ref() != Some(&expected_binding)
            {
                mark_stale_if_possible(self.authority.as_ref(), &existing, input.now).await?;
                bail!("approval.request.stale_recomputed_facts");
            }
            return self.resume_existing_output(existing, input).await;
        }

        let reusable_allowed = input.prepared.origin == ExecutionOrigin::LocalInteractive
            && input.ingress.allows_reusable();
        if reusable_allowed {
            match self
                .authority
                .find_reusable_grant(ReusableGrantQuery {
                    grant_scope_digest: input
                        .prepared
                        .reusable_candidate
                        .grant_scope_digest()
                        .clone(),
                    coverage: input.prepared.reusable_coverage.clone(),
                    ttl_policy: self.ttl_policy.clone(),
                    now: input.now,
                })
                .await?
            {
                ReusableGrantOutcome::Covered(grant) => {
                    return Ok(ScopedOutputApprovalAdmission::Authorized(
                        input.prepared.into_request(
                            ExecutionAuthority::Reusable {
                                request_id: grant.source_request_id,
                                grant_id: grant.grant_id,
                            },
                            true,
                        ),
                    ));
                }
                ReusableGrantOutcome::NotFound
                | ReusableGrantOutcome::Expired
                | ReusableGrantOutcome::Revoked
                | ReusableGrantOutcome::DigestMismatch
                | ReusableGrantOutcome::StructuredScopeMismatch
                | ReusableGrantOutcome::AuthorityWidening => {}
            }
        }

        let candidate = reusable_allowed.then_some(&input.prepared.reusable_candidate);
        let legal_scopes = if reusable_allowed {
            BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session])
        } else {
            BTreeSet::from([ApprovalScope::Once])
        };
        let expires_at =
            input.now + Duration::seconds(self.ttl_policy.request_ttl_seconds() as i64);
        let binding = output_binding_for_request(&input, request_id.clone(), expires_at)?;
        let output_tool_call_id = output_approval_tool_call_id(
            &input.tool_call_id,
            input.prepared.candidate.source_execution_id(),
        );
        let request = ScopedApprovalRequestRecord {
            trust_binding: None,
            request_id,
            requested_execution_id: input.prepared.execution_id.clone(),
            task_id: TaskId(Uuid::parse_str(&input.prepared.task_id)?),
            session_id: SessionId(Uuid::parse_str(&input.prepared.session_id)?),
            turn_id: input.turn_id,
            tool_call_id: output_tool_call_id,
            origin: input.prepared.origin,
            operator_routing_identity: input.prepared.origin.as_str().to_owned(),
            approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
            target_project_id: None,
            tool_name: BROKERED_OUTPUT_TOOL_NAME.to_owned(),
            tool_descriptor_digest: brokered_output_tool_descriptor_digest(),
            risk_classes: BTreeSet::from([RiskClass::WorkspaceWrite]),
            reason_codes: BTreeSet::from(["approval.workspace_write".to_owned()]),
            summary: ApprovalPresentationV1::from_exact_binding(
                BROKERED_OUTPUT_TOOL_NAME,
                input.prepared.plan.execution_plan_digest(),
                candidate,
            )?,
            backend: BackendKind::BrokeredInProcess,
            execution_plan_digest: input.prepared.plan.execution_plan_digest().clone(),
            candidate_grant_scope_digest: candidate.map(|scope| scope.grant_scope_digest().clone()),
            candidate_grant_scope_json: candidate
                .map(GrantScope::to_persistence_json)
                .transpose()?,
            requested_scope: ApprovalScope::Once,
            legal_scopes,
            effective_scope: None,
            policy_revision: BROKERED_OUTPUT_POLICY_REVISION.to_owned(),
            state: ApprovalRequestLifecycle::Pending,
            expires_at,
            decision_actor: None,
            decision_note: None,
            created_at: input.now,
            updated_at: input.now,
        };
        match self
            .authority
            .create_scoped_output_request(request, binding)
            .await?
        {
            CreateScopedApprovalOutcome::Created(record)
            | CreateScopedApprovalOutcome::Duplicate(record) => Ok(
                ScopedOutputApprovalAdmission::Waiting(scoped_snapshot(&record)),
            ),
            CreateScopedApprovalOutcome::Conflict => {
                bail!("approval.request.conflict_recomputed_facts")
            }
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    #[cfg(test)]
    async fn resume_existing_output(
        &self,
        record: ScopedApprovalRequestRecord,
        input: ScopedOutputApprovalHandoffInput,
    ) -> Result<ScopedOutputApprovalAdmission> {
        match record.state {
            ApprovalRequestLifecycle::Pending => Ok(ScopedOutputApprovalAdmission::Waiting(
                scoped_snapshot(&record),
            )),
            ApprovalRequestLifecycle::Approved
                if record.effective_scope == Some(ApprovalScope::Once) =>
            {
                Ok(ScopedOutputApprovalAdmission::Authorized(
                    input.prepared.into_request(
                        ExecutionAuthority::Once {
                            request_id: record.request_id,
                        },
                        false,
                    ),
                ))
            }
            ApprovalRequestLifecycle::Approved => {
                let digest = record
                    .candidate_grant_scope_digest
                    .clone()
                    .ok_or_else(|| anyhow!("approval.request.stale_scope"))?;
                match self
                    .authority
                    .find_reusable_grant(ReusableGrantQuery {
                        grant_scope_digest: digest,
                        coverage: input.prepared.reusable_coverage.clone(),
                        ttl_policy: self.ttl_policy.clone(),
                        now: input.now,
                    })
                    .await?
                {
                    ReusableGrantOutcome::Covered(grant) => Ok(
                        ScopedOutputApprovalAdmission::Authorized(input.prepared.into_request(
                            ExecutionAuthority::Reusable {
                                request_id: record.request_id,
                                grant_id: grant.grant_id,
                            },
                            true,
                        )),
                    ),
                    _ => bail!("approval.request.reusable_authority_unavailable"),
                }
            }
            ApprovalRequestLifecycle::Denied
            | ApprovalRequestLifecycle::Expired
            | ApprovalRequestLifecycle::Stale
            | ApprovalRequestLifecycle::Orphaned
            | ApprovalRequestLifecycle::Consumed => {
                bail!("approval.request.authority_unavailable")
            }
        }
    }

    #[cfg(test)]
    pub(crate) async fn resume_brokered_output(
        &self,
        record: &ScopedApprovalRequestRecord,
        prepared: PreparedBrokeredOutputApproval,
        now: OffsetDateTime,
    ) -> Result<BrokeredOutputApplyRequest> {
        ensure!(
            record.state == ApprovalRequestLifecycle::Approved
                && record.tool_name == BROKERED_OUTPUT_TOOL_NAME
                && record.backend == BackendKind::BrokeredInProcess
                && record.risk_classes == BTreeSet::from([RiskClass::WorkspaceWrite])
                && record.policy_revision == BROKERED_OUTPUT_POLICY_REVISION
                && now < record.expires_at,
            "approval.output.authority_unavailable"
        );
        let binding = self
            .authority
            .get_pending_output_binding(&record.request_id)
            .await?
            .ok_or_else(|| anyhow!("approval.output.binding_missing"))?;
        binding.validate_request(record)?;
        ensure!(
            binding.candidate() == &prepared.candidate
                && binding.workspace_id() == prepared.workspace_id
                && binding.workspace_root().to_str()
                    == Some(prepared.plan.workspace_root().display_path())
                && binding.session_id().0.to_string() == prepared.session_id
                && binding.task_id().0.to_string() == prepared.task_id
                && record.requested_execution_id == prepared.execution_id
                && record.execution_plan_digest == *prepared.plan.execution_plan_digest()
                && record.origin == prepared.origin,
            "approval.output.binding_mismatch"
        );
        match record.effective_scope {
            Some(ApprovalScope::Once) => Ok(prepared.into_request(
                ExecutionAuthority::Once {
                    request_id: record.request_id.clone(),
                },
                false,
            )),
            Some(ApprovalScope::Session) => {
                let digest = record
                    .candidate_grant_scope_digest
                    .clone()
                    .ok_or_else(|| anyhow!("approval.output.reusable_scope_missing"))?;
                ensure!(
                    digest == *prepared.reusable_candidate.grant_scope_digest(),
                    "approval.output.reusable_scope_mismatch"
                );
                match self
                    .authority
                    .find_reusable_grant(ReusableGrantQuery {
                        grant_scope_digest: digest,
                        coverage: prepared.reusable_coverage.clone(),
                        ttl_policy: self.ttl_policy.clone(),
                        now,
                    })
                    .await?
                {
                    ReusableGrantOutcome::Covered(grant) => Ok(prepared.into_request(
                        ExecutionAuthority::Reusable {
                            request_id: record.request_id.clone(),
                            grant_id: grant.grant_id,
                        },
                        true,
                    )),
                    _ => bail!("approval.output.reusable_authority_unavailable"),
                }
            }
            _ => bail!("approval.output.authority_unavailable"),
        }
    }

    /// Recovers and re-validates a persisted scoped process continuation from
    /// SQLite without relying on in-memory process state.
    ///
    /// Recovery guarantees:
    /// - Refuses blind replay if an execution intent is already `Starting`,
    ///   `Running`, or `StartAmbiguous` (crash during execution with unknown effect).
    /// - Re-validates request lifecycle, expiry, structured continuation binding,
    ///   canonicalized input digest, plan/exec digests, and reusable grant
    ///   revocation state.
    /// - Rebuilds ephemeral staging (e.g. `opaque_shell`) when missing and
    ///   verifies exact tree/executable digests; if safe rebuild fails, marks
    ///   the request `Stale`, retires the continuation, and requires re-request.
    #[cfg(test)]
    pub(crate) async fn resume_registered_for_test(
        &self,
        request_id: &str,
    ) -> Result<PreparedSandboxContinuation> {
        self.resume_registered(request_id, OffsetDateTime::now_utc())
            .await
    }

    pub(crate) async fn resume_registered(
        &self,
        request_id: &str,
        now: OffsetDateTime,
    ) -> Result<PreparedSandboxContinuation> {
        #[cfg(test)]
        if self.test_fault == ScopedApprovalHandoffTestFault::ResumeFails {
            bail!("approval.trust.test_resume_failed");
        }
        let parsed_id = ScopedApprovalRequestId::parse(request_id)?;
        let record = self
            .authority
            .get_scoped_request(&parsed_id)
            .await?
            .ok_or_else(|| anyhow!("approval.continuation_orphaned"))?;
        let persisted = self
            .authority
            .get_scoped_process_continuation(&parsed_id)
            .await?
            .ok_or_else(|| anyhow!("approval.continuation_orphaned"))?;

        // 1. Execution fencing / unknown-effect guard: NEVER blindly replay if
        //    activation was already attempted or effect is ambiguous.
        if let Some(intent) = self
            .authority
            .get_execution_intent(&record.requested_execution_id)
            .await?
        {
            if matches!(
                intent.state,
                ExecutionAuditState::Starting
                    | ExecutionAuditState::Running
                    | ExecutionAuditState::StartAmbiguous
            ) {
                bail!("approval.recovery.execution_effect_unknown");
            }
            if intent.state.is_terminal() {
                bail!("approval.request.authority_unavailable");
            }
        }

        // 2. Lifecycle, expiry, and structured continuation revalidation.
        match record.state {
            ApprovalRequestLifecycle::Pending => bail!("approval.continuation_not_approved"),
            ApprovalRequestLifecycle::Approved => {}
            _ => bail!("approval.request.authority_unavailable"),
        }
        if now >= record.expires_at || now >= persisted.continuation.expires_at {
            let _ = self
                .authority
                .retire_scoped_process_continuation(&parsed_id)
                .await;
            bail!("approval.request.expired");
        }
        if let Err(err) = persisted
            .continuation
            .validate_against_request(&record, &persisted.input_json)
        {
            mark_stale_if_possible(self.authority.as_ref(), &record, now).await?;
            let _ = self
                .authority
                .retire_scoped_process_continuation(&parsed_id)
                .await;
            return Err(err);
        }

        let plan = Arc::new(SandboxExecutionPlan::from_persistence_json(
            &persisted.execution_plan_json,
        )?);
        let exec = SandboxExecRequest::from_persistence_json(&persisted.exec_request_json)?;
        if plan.execution_plan_digest() != &record.execution_plan_digest
            || plan.request_identity().request_digest() != exec.request_digest()
            || plan.execution_id() != &record.requested_execution_id
            || plan.policy_revision() != record.policy_revision
            || plan.origin() != record.origin
        {
            mark_stale_if_possible(self.authority.as_ref(), &record, now).await?;
            let _ = self
                .authority
                .retire_scoped_process_continuation(&parsed_id)
                .await;
            bail!("approval.request.stale_recomputed_facts");
        }

        // 3. Resolve Once vs Reusable authority (checking grant revocation/expiry).
        let (authority, reusable_coverage) = match record.effective_scope {
            Some(ApprovalScope::Once) => (
                ExecutionAuthority::Once {
                    request_id: record.request_id.clone(),
                },
                None,
            ),
            Some(ApprovalScope::Session | ApprovalScope::ExactRule) => {
                let coverage_json = persisted
                    .reusable_coverage_json
                    .as_deref()
                    .ok_or_else(|| anyhow!("approval.request.stale_scope"))?;
                let coverage = GrantCoverageRequest::from_persistence_json(coverage_json)?;
                let digest = record
                    .candidate_grant_scope_digest
                    .clone()
                    .ok_or_else(|| anyhow!("approval.request.stale_scope"))?;
                match self
                    .authority
                    .find_reusable_grant(ReusableGrantQuery {
                        grant_scope_digest: digest,
                        coverage: coverage.clone(),
                        ttl_policy: self.ttl_policy.clone(),
                        now,
                    })
                    .await?
                {
                    ReusableGrantOutcome::Covered(grant) => (
                        ExecutionAuthority::Reusable {
                            request_id: record.request_id.clone(),
                            grant_id: grant.grant_id,
                        },
                        Some(coverage),
                    ),
                    _ => bail!("approval.request.reusable_authority_unavailable"),
                }
            }
            None => bail!("approval.request.authority_unavailable"),
        };

        // 4. Rebuild & cryptographically verify ephemeral staging resources if required.
        let staging_guard = if let Some(spec) = &persisted.ephemeral_staging {
            match crate::app::opaque_shell_admission::rebuild_opaque_shell_staging(spec) {
                Ok(guard) => Some(Arc::new(guard)),
                Err(_) => {
                    mark_stale_if_possible(self.authority.as_ref(), &record, now).await?;
                    let _ = self
                        .authority
                        .retire_scoped_process_continuation(&parsed_id)
                        .await;
                    bail!("approval.recovery.rebuild_failed_rerequest_required");
                }
            }
        } else {
            None
        };

        // 5. Retire the one-shot persisted continuation once handed off for execution.
        let _ = self
            .authority
            .retire_scoped_process_continuation(&parsed_id)
            .await?;

        Ok(PreparedSandboxContinuation {
            plan,
            exec,
            _staging: staging_guard,
            authority,
            reusable_coverage,
            input_json: persisted.input_json,
            completion_mode: persisted.completion_mode,
            sandbox_profile_name: persisted.sandbox_profile_name,
            estimated_tool_units: persisted.estimated_tool_units,
        })
    }

    /// Best-effort rollback for a `trusted_session` auto-approval that could not
    /// be audited or resumed.
    ///
    /// The request is withdrawn from an executable state
    /// (`Stale`/`Expired`/`Orphaned`) and its persisted continuation is always
    /// retired, so an un-audited or un-resumable authority can never execute
    /// later. Failures are logged (never silently swallowed); the caller fails
    /// the call closed regardless.
    pub(crate) async fn withdraw_trust_auto_approval(
        &self,
        request_id: &str,
        reason_code: &str,
        now: OffsetDateTime,
    ) {
        #[cfg(test)]
        let transition_failure_injected =
            self.test_fault == ScopedApprovalHandoffTestFault::WithdrawTransitionFails;
        #[cfg(not(test))]
        let transition_failure_injected = false;

        if transition_failure_injected {
            tracing::error!(
                request_id,
                reason_code,
                "trust auto-approval withdrawal transition failed (test injection)"
            );
        } else if let Err(error) = self
            .transition_trust_approval_out_of_executable_state(request_id, reason_code, now)
            .await
        {
            tracing::error!(
                %error,
                request_id,
                reason_code,
                "trust auto-approval withdrawal could not leave the executable state"
            );
        }
        // Even if the state transition failed, the continuation must not remain
        // resumable.
        if let Err(error) = self.discard_registered(request_id).await {
            tracing::error!(
                %error,
                request_id,
                "trust auto-approval withdrawal could not retire the continuation"
            );
        }
    }

    async fn transition_trust_approval_out_of_executable_state(
        &self,
        request_id: &str,
        reason_code: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        let Ok(Some(record)) = self.get_scoped_request(request_id).await else {
            return Ok(());
        };
        if record.state != ApprovalRequestLifecycle::Approved {
            return Ok(());
        }
        // `Approved` can legally move to any of these; any of them stops
        // `resume_registered` from handing out the continuation.
        for next_state in [
            ApprovalRequestLifecycle::Stale,
            ApprovalRequestLifecycle::Expired,
            ApprovalRequestLifecycle::Orphaned,
        ] {
            match self
                .authority
                .transition_scoped_request(TransitionScopedRequestCommand {
                    request_id: record.request_id.clone(),
                    expected_state: ApprovalRequestLifecycle::Approved,
                    expected_updated_at: record.updated_at,
                    next_state,
                    reason_code: reason_code.to_owned(),
                    now,
                })
                .await
            {
                Ok(
                    TransitionScopedRequestOutcome::Transitioned(_)
                    | TransitionScopedRequestOutcome::AlreadyApplied(_),
                ) => return Ok(()),
                Ok(
                    TransitionScopedRequestOutcome::Conflict
                    | TransitionScopedRequestOutcome::IllegalTransition,
                ) => continue,
                Err(error) => return Err(error),
            }
        }
        bail!("approval.trust.withdrawal_transition_unavailable")
    }

    pub(crate) async fn discard_registered(&self, request_id: &str) -> Result<()> {
        if let Ok(parsed) = ScopedApprovalRequestId::parse(request_id) {
            let _ = self
                .authority
                .retire_scoped_process_continuation(&parsed)
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn discard_turn(&self, session_id: &SessionId, turn_id: &str) -> Result<()> {
        let _ = self
            .authority
            .retire_scoped_process_continuations_for_turn(session_id, turn_id)
            .await?;
        Ok(())
    }

    async fn resume_existing(
        &self,
        record: ScopedApprovalRequestRecord,
        input: ScopedApprovalHandoffInput,
    ) -> Result<ScopedApprovalAdmission> {
        match record.state {
            ApprovalRequestLifecycle::Pending => {
                Ok(ScopedApprovalAdmission::Waiting(scoped_snapshot(&record)))
            }
            ApprovalRequestLifecycle::Approved => {
                let staging_guard = input
                    .staging_spec
                    .as_ref()
                    .map(crate::app::opaque_shell_admission::rebuild_opaque_shell_staging)
                    .transpose()?
                    .map(Arc::new);
                if record.effective_scope == Some(ApprovalScope::Once) {
                    return Ok(ScopedApprovalAdmission::Reusable(
                        PreparedSandboxContinuation {
                            plan: input.plan.clone(),
                            exec: input.exec.clone(),
                            _staging: staging_guard,
                            authority: ExecutionAuthority::Once {
                                request_id: record.request_id,
                            },
                            reusable_coverage: None,
                            input_json: input.input_json.clone(),
                            completion_mode: input.completion_mode.clone(),
                            sandbox_profile_name: input.sandbox_profile_name.clone(),
                            estimated_tool_units: input.estimated_tool_units,
                        },
                    ));
                }
                let (_, coverage) = effective_reusable_candidate(&input, record.origin)?;
                let coverage = coverage.ok_or_else(|| anyhow!("approval.request.stale_scope"))?;
                let digest = record
                    .candidate_grant_scope_digest
                    .clone()
                    .ok_or_else(|| anyhow!("approval.request.stale_scope"))?;
                match self
                    .authority
                    .find_reusable_grant(ReusableGrantQuery {
                        grant_scope_digest: digest,
                        coverage: coverage.clone(),
                        ttl_policy: self.ttl_policy.clone(),
                        now: input.now,
                    })
                    .await?
                {
                    ReusableGrantOutcome::Covered(grant) => Ok(ScopedApprovalAdmission::Reusable(
                        PreparedSandboxContinuation {
                            plan: input.plan.clone(),
                            exec: input.exec.clone(),
                            _staging: staging_guard,
                            authority: ExecutionAuthority::Reusable {
                                request_id: record.request_id,
                                grant_id: grant.grant_id,
                            },
                            reusable_coverage: Some(coverage.clone()),
                            input_json: input.input_json.clone(),
                            completion_mode: input.completion_mode.clone(),
                            sandbox_profile_name: input.sandbox_profile_name.clone(),
                            estimated_tool_units: input.estimated_tool_units,
                        },
                    )),
                    _ => bail!("approval.request.reusable_authority_unavailable"),
                }
            }
            ApprovalRequestLifecycle::Denied
            | ApprovalRequestLifecycle::Expired
            | ApprovalRequestLifecycle::Stale
            | ApprovalRequestLifecycle::Orphaned
            | ApprovalRequestLifecycle::Consumed => {
                bail!("approval.request.authority_unavailable")
            }
        }
    }

    pub(crate) async fn get_scoped_request(
        &self,
        request_id: &str,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        let request_id = ScopedApprovalRequestId::parse(request_id)?;
        self.authority.get_scoped_request(&request_id).await
    }

    pub(crate) async fn abandon_document_request(&self, id: &str, expired: bool) -> Result<()> {
        if let Some(record) = self.get_scoped_request(id).await? {
            ensure!(
                record.tool_name == "document.export",
                "approval.document.binding_mismatch"
            );
            if matches!(
                record.state,
                ApprovalRequestLifecycle::Pending | ApprovalRequestLifecycle::Approved
            ) {
                match self
                    .authority
                    .transition_scoped_request(TransitionScopedRequestCommand {
                        request_id: record.request_id,
                        expected_state: record.state,
                        expected_updated_at: record.updated_at,
                        next_state: if expired {
                            ApprovalRequestLifecycle::Expired
                        } else {
                            ApprovalRequestLifecycle::Orphaned
                        },
                        reason_code: if expired {
                            "approval_expired_fail_closed"
                        } else {
                            "document_export_abandoned"
                        }
                        .into(),
                        now: OffsetDateTime::now_utc(),
                    })
                    .await?
                {
                    TransitionScopedRequestOutcome::Transitioned(_)
                    | TransitionScopedRequestOutcome::AlreadyApplied(_) => {}
                    _ => bail!("approval.document.abandon_conflict"),
                }
            }
        }
        self.discard_registered(id).await
    }

    pub(crate) async fn get_pending_output_binding(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<PendingBrokeredOutputBinding> {
        self.authority
            .get_pending_output_binding(request_id)
            .await?
            .ok_or_else(|| anyhow!("approval.output.binding_missing"))
    }

    pub(crate) async fn brokered_output_apply_succeeded(
        &self,
        request: &ScopedApprovalRequestRecord,
    ) -> Result<bool> {
        ensure!(
            request.tool_name == BROKERED_OUTPUT_TOOL_NAME
                && matches!(
                    request.state,
                    ApprovalRequestLifecycle::Approved | ApprovalRequestLifecycle::Consumed
                ),
            "approval.output.effect_request_invalid"
        );
        let Some(intent) = self
            .authority
            .get_execution_intent(&request.requested_execution_id)
            .await?
        else {
            return Ok(false);
        };
        ensure!(
            intent.request_id == request.request_id
                && intent.effect_kind == ExecutionEffectKind::BrokeredOutputApply
                && intent.execution_plan_digest == request.execution_plan_digest
                && match request.effective_scope {
                    Some(ApprovalScope::Once) => intent.grant_scope_digest.is_none(),
                    Some(ApprovalScope::Session) => {
                        intent.grant_scope_digest == request.candidate_grant_scope_digest
                    }
                    _ => false,
                },
            "approval.output.effect_binding_mismatch"
        );
        Ok(intent.state == ExecutionAuditState::Succeeded)
    }

    pub(crate) async fn list_expired_pending_output_requests(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        self.authority
            .list_expired_pending_output_requests(limit, now)
            .await
    }

    pub(crate) async fn expire_pending_output_request(
        &self,
        record: &ScopedApprovalRequestRecord,
        now: OffsetDateTime,
    ) -> Result<bool> {
        if record.state == ApprovalRequestLifecycle::Expired {
            return Ok(false);
        }
        ensure!(
            record.state == ApprovalRequestLifecycle::Pending,
            "approval.output.expiry_state_invalid"
        );
        match self
            .authority
            .transition_scoped_request(TransitionScopedRequestCommand {
                request_id: record.request_id.clone(),
                expected_state: ApprovalRequestLifecycle::Pending,
                expected_updated_at: record.updated_at,
                next_state: ApprovalRequestLifecycle::Expired,
                reason_code: "approval_expired_fail_closed".to_owned(),
                now,
            })
            .await?
        {
            TransitionScopedRequestOutcome::Transitioned(_) => Ok(true),
            TransitionScopedRequestOutcome::AlreadyApplied(_) => Ok(false),
            TransitionScopedRequestOutcome::Conflict
            | TransitionScopedRequestOutcome::IllegalTransition => {
                bail!("approval.output.expiry_transition_conflict")
            }
        }
    }

    pub(crate) async fn retire_expired_output_binding(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<()> {
        self.authority
            .retire_expired_output_binding(request_id)
            .await?;
        Ok(())
    }

    pub(crate) async fn get_projection(
        &self,
        request_id: &str,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        Ok(self
            .get_scoped_request(request_id)
            .await?
            .as_ref()
            .map(scoped_compatibility_projection))
    }

    /// Create a bindingless Once scoped request for an explicit `approval:`
    /// prompt. The prompt authorizes nothing beyond confirming its own task; it
    /// never carries a policy replay binding and never dispatches a tool.
    pub(crate) async fn admit_prompt(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        requested_action: &str,
        ingress: &TrustedIngressContext,
        now: OffsetDateTime,
    ) -> Result<ApprovalRequestSnapshot> {
        let record = prompt_request_record(
            session,
            task,
            requested_action,
            ingress,
            now,
            &self.ttl_policy,
        )?;
        match self.authority.create_scoped_request(record).await? {
            CreateScopedApprovalOutcome::Created(record)
            | CreateScopedApprovalOutcome::Duplicate(record) => {
                Ok(scoped_compatibility_projection(&record))
            }
            CreateScopedApprovalOutcome::Conflict => bail!("approval.request.conflict"),
        }
    }

    /// Scheduled approvals confirm a task only; execution remains subject to
    /// the scheduler's action gate. They share the prompt Once transaction.
    pub(crate) async fn admit_scheduled_confirmation(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        requested_action: &str,
        request_id: ScopedApprovalRequestId,
        now: OffsetDateTime,
    ) -> Result<String> {
        let mut record = prompt_request_record(
            session,
            task,
            requested_action,
            &TrustedIngressContext::scheduler(),
            now,
            &self.ttl_policy,
        )?;
        record.request_id = request_id;
        // Scheduler ingress is restricted to Once, but human review uses the
        // configured request TTL rather than the ACP transport's short window.
        record.expires_at = now + Duration::seconds(self.ttl_policy.request_ttl_seconds() as i64);
        record
            .reason_codes
            .insert("scheduled_automation".to_owned());
        match self.authority.create_scoped_request(record).await? {
            CreateScopedApprovalOutcome::Created(record)
            | CreateScopedApprovalOutcome::Duplicate(record) => Ok(record.request_id.to_string()),
            CreateScopedApprovalOutcome::Conflict => bail!("approval.request.conflict"),
        }
    }

    /// Expired bindingless prompts and policy-tool requests, bounded by `limit`,
    /// for the shared Once expiry sweep.
    pub(crate) async fn list_expired_once_requests(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        self.authority
            .list_expired_scoped_requests(limit, now)
            .await
    }

    /// Already-EXPIRED policy/prompt requests whose task is still waiting, for
    /// settling a task left behind by a partially completed sweep.
    pub(crate) async fn list_expired_once_needing_finalization(
        &self,
        limit: usize,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        self.authority
            .list_expired_once_requests_needing_finalization(limit)
            .await
    }

    /// Fail-closed terminate a still-pending Once request without consuming it.
    pub(crate) async fn expire_once_request(
        &self,
        record: &ScopedApprovalRequestRecord,
        now: OffsetDateTime,
    ) -> Result<bool> {
        match self
            .authority
            .transition_scoped_request(TransitionScopedRequestCommand {
                request_id: record.request_id.clone(),
                expected_state: record.state,
                expected_updated_at: record.updated_at,
                next_state: ApprovalRequestLifecycle::Expired,
                reason_code: "approval_expired_fail_closed".to_owned(),
                now,
            })
            .await?
        {
            TransitionScopedRequestOutcome::Transitioned(_) => Ok(true),
            TransitionScopedRequestOutcome::AlreadyApplied(_)
            | TransitionScopedRequestOutcome::Conflict
            | TransitionScopedRequestOutcome::IllegalTransition => Ok(false),
        }
    }

    /// Deny a still-pending scoped request for a task that is being canceled.
    /// Returns the transitioned record when a Pending request was closed.
    pub(crate) async fn deny_pending_for_task(
        &self,
        task_id: &TaskId,
        _note: &str,
        now: OffsetDateTime,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        let Some(record) = self
            .authority
            .get_latest_scoped_request_for_task(task_id)
            .await?
        else {
            return Ok(None);
        };
        if record.state != ApprovalRequestLifecycle::Pending {
            return Ok(None);
        }
        match self
            .authority
            .transition_scoped_request(TransitionScopedRequestCommand {
                request_id: record.request_id.clone(),
                expected_state: ApprovalRequestLifecycle::Pending,
                expected_updated_at: record.updated_at,
                next_state: ApprovalRequestLifecycle::Denied,
                reason_code: "approval_canceled".to_owned(),
                now,
            })
            .await?
        {
            TransitionScopedRequestOutcome::Transitioned(record) => Ok(Some(record)),
            TransitionScopedRequestOutcome::AlreadyApplied(_)
            | TransitionScopedRequestOutcome::Conflict
            | TransitionScopedRequestOutcome::IllegalTransition => Ok(None),
        }
    }

    /// Consume an approved bindingless prompt exactly once via the shared Once
    /// transaction. There is no replay input and no tool dispatch follows.
    pub(crate) async fn consume_prompt(
        &self,
        trusted_actor: Option<zen_agent_domain::ActorContext>,
        request_id: &ScopedApprovalRequestId,
        expected_updated_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<zen_agent_ports::ConsumePromptOutcome> {
        let expected_breaker_epoch = self.current_breaker_epoch().await?;
        self.authority
            .consume_prompt_request(zen_agent_domain::ConsumePolicyToolCommand {
                trusted_actor,
                request_id: request_id.clone(),
                expected_updated_at,
                expected_breaker_epoch,
                now,
            })
            .await
    }

    pub(crate) async fn approval_required_projection(
        &self,
        request_id: &str,
    ) -> Result<Option<ApprovalRequiredPayload>> {
        Ok(self
            .get_scoped_request(request_id)
            .await?
            .as_ref()
            .map(scoped_approval_required_projection))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn decide_once(
        &self,
        record: &ScopedApprovalRequestRecord,
        decision: ApprovalDecision,
        ingress: TrustedIngressContext,
        session_restriction: SessionAuthorityRestriction,
        note: String,
        now: OffsetDateTime,
    ) -> Result<DecideScopedApprovalOutcome> {
        self.decide_with_scope(
            record,
            decision,
            ApprovalScope::Once,
            ingress,
            session_restriction,
            note,
            now,
        )
        .await
    }

    pub(crate) async fn decide_with_scope(
        &self,
        record: &ScopedApprovalRequestRecord,
        decision: ApprovalDecision,
        selected_scope: ApprovalScope,
        ingress: TrustedIngressContext,
        session_restriction: SessionAuthorityRestriction,
        note: String,
        now: OffsetDateTime,
    ) -> Result<DecideScopedApprovalOutcome> {
        self.decide_with_scope_and_trust_binding(
            record,
            decision,
            selected_scope,
            ingress,
            session_restriction,
            note,
            now,
            None,
        )
        .await
    }

    /// Decision path that can persist a typed `trusted_session` binding with
    /// the approval. Every other decision passes `None`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn decide_with_scope_and_trust_binding(
        &self,
        record: &ScopedApprovalRequestRecord,
        decision: ApprovalDecision,
        selected_scope: ApprovalScope,
        ingress: TrustedIngressContext,
        session_restriction: SessionAuthorityRestriction,
        note: String,
        now: OffsetDateTime,
        trust_binding: Option<zen_agent_domain::TrustedSessionApprovalBinding>,
    ) -> Result<DecideScopedApprovalOutcome> {
        if record.tool_name == "document.export" {
            ensure!(
                ingress.origin() == Some(ExecutionOrigin::LocalInteractive)
                    && selected_scope == ApprovalScope::Once,
                "approval.document.local_once_required"
            );
        }
        let ingress = ingress.with_session_restriction(session_restriction);
        // An explicit prompt's origin is fixed by the server when the request is
        // created; an unclassified control-plane confirmation therefore uses the
        // recorded origin instead of letting the caller assert one.
        let origin = match ingress.origin() {
            Some(origin) => origin,
            None if record.tool_name == "approval.prompt" => record.origin,
            None => bail!("approval.ingress.unclassified"),
        };
        let actor = format!("{}:control-plane", origin.as_str());
        self.authority
            .decide_scoped_request(DecideScopedApprovalCommand {
                trust_binding,
                trusted_actor: ingress.actor().cloned(),
                request_id: record.request_id.clone(),
                expected_updated_at: record.updated_at,
                decision,
                selected_scope,
                actor,
                note,
                ttl_policy: self.ttl_policy.clone(),
                now,
            })
            .await
    }

    /// Approves a pending `FixedProgram` scoped request on behalf of an active
    /// `v0.28.0` `trusted_session` grant.
    ///
    /// The caller has already enforced the G2 eligibility gate and durably
    /// recorded `approval.trust.auto_approved`. This method performs the real
    /// authority transition, always with [`ApprovalScope::Once`], so a trust
    /// grant can never mint a reusable `Session` authority, and persists the
    /// typed trust binding with the decision. Any transition that does not end
    /// `Approved`/`Once` fails closed; no continuation is issued.
    pub(crate) async fn auto_approve_once(
        &self,
        request_id: &str,
        ingress: TrustedIngressContext,
        session_restriction: SessionAuthorityRestriction,
        note: String,
        now: OffsetDateTime,
        trust_binding: zen_agent_domain::TrustedSessionApprovalBinding,
    ) -> Result<ScopedApprovalRequestRecord> {
        #[cfg(test)]
        if self.test_fault == ScopedApprovalHandoffTestFault::DecideFails {
            bail!("approval.trust.test_decide_failed");
        }
        let record = self
            .get_scoped_request(request_id)
            .await?
            .ok_or_else(|| anyhow!("approval.trust.request_missing"))?;
        match self
            .decide_with_scope_and_trust_binding(
                &record,
                ApprovalDecision::Approve,
                ApprovalScope::Once,
                ingress,
                session_restriction,
                note,
                now,
                Some(trust_binding),
            )
            .await?
        {
            DecideScopedApprovalOutcome::Resolved(record)
            | DecideScopedApprovalOutcome::AlreadyResolved(record) => {
                ensure!(
                    record.state == ApprovalRequestLifecycle::Approved
                        && record.effective_scope == Some(ApprovalScope::Once),
                    "approval.trust.auto_approval_rejected"
                );
                Ok(record)
            }
            DecideScopedApprovalOutcome::Expired(_) => bail!("approval.trust.request_expired"),
            DecideScopedApprovalOutcome::ScopeUnavailable => {
                bail!("approval.trust.scope_unavailable")
            }
            DecideScopedApprovalOutcome::Conflict => bail!("approval.trust.decision_conflict"),
        }
    }
}

pub(crate) fn select_approval_scope(
    requested_scope: Option<ApprovalScope>,
    remember_for_profile: bool,
    legal_scopes: &BTreeSet<ApprovalScope>,
) -> Result<ApprovalScope> {
    if requested_scope.is_some() && remember_for_profile {
        bail!("approval.scope.explicit_with_legacy_remember");
    }
    let selected = match (requested_scope, remember_for_profile) {
        (Some(scope), false) => scope,
        (None, true) if legal_scopes.contains(&ApprovalScope::ExactRule) => {
            ApprovalScope::ExactRule
        }
        (None, _) => ApprovalScope::Once,
        (Some(_), true) => unreachable!("explicit legacy combination rejected above"),
    };
    ensure!(
        legal_scopes.contains(&selected),
        "approval.scope.unavailable"
    );
    Ok(selected)
}

fn build_persisted_scoped_continuation(
    request: &ScopedApprovalRequestRecord,
    input: &ScopedApprovalHandoffInput,
    reusable_coverage: Option<&GrantCoverageRequest>,
    expected_breaker_epoch: u64,
) -> Result<PersistedScopedContinuation> {
    let owner_id = input
        .ingress
        .actor()
        .map(zen_agent_domain::ActorContext::user_id)
        .unwrap_or_else(UserId::local_single_user);
    let canonical_input_digest = canonical_json_digest(&input.input_json)?;
    let continuation = StructuredApprovalContinuation {
        schema_revision: 1,
        owner_id,
        tenant_project_id: request.target_project_id,
        workspace_id: input.plan.workspace_id().to_owned(),
        session_id: request.session_id.clone(),
        task_id: request.task_id.clone(),
        turn_id: request.turn_id.clone(),
        tool_call_id: request.tool_call_id.clone(),
        origin: request.origin,
        tool_name: request.tool_name.clone(),
        canonical_input_digest,
        tool_descriptor_digest: request.tool_descriptor_digest.clone(),
        execution_plan_digest: request.execution_plan_digest.clone(),
        risk_classes: request.risk_classes.clone(),
        sandbox_profile_name: input.sandbox_profile_name.clone(),
        backend: request.backend,
        requested_scope: request.requested_scope,
        legal_scopes: request.legal_scopes.clone(),
        approver_route: request.approver_route,
        target_project_id: request.target_project_id,
        policy_revision: request.policy_revision.clone(),
        expires_at: request.expires_at,
        expected_breaker_epoch,
        fencing_state: ContinuationFencingState::Pending,
    };
    let persisted = PersistedScopedContinuation {
        schema_revision: 1,
        continuation,
        execution_plan_json: input.plan.to_persistence_json()?,
        exec_request_json: input.exec.to_persistence_json()?,
        input_json: input.input_json.clone(),
        completion_mode: input.completion_mode.clone(),
        sandbox_profile_name: input.sandbox_profile_name.clone(),
        estimated_tool_units: input.estimated_tool_units,
        reusable_coverage_json: reusable_coverage
            .map(GrantCoverageRequest::to_persistence_json)
            .transpose()?,
        ephemeral_staging: input.staging_spec.clone(),
        ingress_origin: request.origin,
        ingress_allows_reusable: input.ingress.allows_reusable(),
    };
    persisted.validate()?;
    Ok(persisted)
}

fn validate_server_facts(input: &ScopedApprovalHandoffInput) -> Result<ExecutionOrigin> {
    let origin = input
        .ingress
        .origin()
        .ok_or_else(|| anyhow!("approval.ingress.unclassified"))?;
    ensure!(
        origin == input.plan.origin(),
        "approval.ingress.plan_mismatch"
    );
    if input.plan.backend() == BackendKind::HostElevated
        || input
            .plan
            .risk()
            .classes()
            .contains(&RiskClass::HostElevation)
    {
        bail!("sandbox.host_elevation.unavailable_v0200");
    }
    ensure!(
        matches!(
            input.plan.approval_mode(),
            ApprovalMode::Approve | ApprovalMode::ApproveOnce
        ),
        "approval.request.not_required"
    );
    if !matches!(
        origin,
        ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
    ) {
        ensure!(
            input.plan.backend() == BackendKind::Docker,
            "approval.ingress.verified_docker_required"
        );
    } else if origin == ExecutionOrigin::Acp && input.plan.backend() != BackendKind::Docker {
        ensure!(
            matches!(
                input.plan.process().operation,
                zen_agent_domain::ProcessOperationKind::OpaqueShell
                    | zen_agent_domain::ProcessOperationKind::ShellReadOnly
                    | zen_agent_domain::ProcessOperationKind::FixedProgram
            ) && input.plan.approval_mode() == ApprovalMode::ApproveOnce,
            "approval.ingress.verified_docker_required"
        );
    }
    Ok(origin)
}

fn effective_reusable_candidate(
    input: &ScopedApprovalHandoffInput,
    origin: ExecutionOrigin,
) -> Result<(Option<&GrantScope>, Option<&GrantCoverageRequest>)> {
    match (&input.reusable_candidate, &input.reusable_coverage) {
        (None, None) => Ok((None, None)),
        (Some(candidate), Some(coverage)) => {
            if origin != ExecutionOrigin::LocalInteractive || !input.ingress.allows_reusable() {
                return Ok((None, None));
            }
            ensure!(
                candidate.covers(coverage, input.now, false) == GrantCoverage::Covered,
                "approval.reusable_candidate_mismatch"
            );
            ensure!(
                input
                    .plan
                    .legal_approval_scopes()
                    .contains(&candidate.scope()),
                "approval.reusable_scope_illegal"
            );
            Ok((Some(candidate), Some(coverage)))
        }
        _ => bail!("approval.reusable_candidate_incomplete"),
    }
}

fn deterministic_request_id(input: &ScopedApprovalHandoffInput) -> ScopedApprovalRequestId {
    let material = format!(
        "v1\n{}\n{}\n{}\n{}\n{}",
        input.plan.execution_id(),
        input.plan.task_id(),
        input.plan.session_id(),
        input.turn_id,
        input.tool_call_id
    );
    ScopedApprovalRequestId::parse(
        &Uuid::new_v5(&REQUEST_ID_NAMESPACE, material.as_bytes()).to_string(),
    )
    .expect("UUID v5 is lowercase and hyphenated")
}

#[cfg_attr(not(test), allow(dead_code))]
fn deterministic_output_request_id(
    input: &ScopedOutputApprovalHandoffInput,
) -> ScopedApprovalRequestId {
    let material = format!(
        "v1\n{}\n{}\n{}\n{}\n{}",
        input.prepared.execution_id,
        input.prepared.task_id,
        input.prepared.session_id,
        input.turn_id,
        input.tool_call_id
    );
    ScopedApprovalRequestId::parse(
        &Uuid::new_v5(&OUTPUT_REQUEST_ID_NAMESPACE, material.as_bytes()).to_string(),
    )
    .expect("UUID v5 is lowercase and hyphenated")
}

#[cfg(test)]
fn output_binding_for_request(
    input: &ScopedOutputApprovalHandoffInput,
    request_id: ScopedApprovalRequestId,
    expires_at: OffsetDateTime,
) -> Result<PendingBrokeredOutputBinding> {
    PendingBrokeredOutputBinding::new(
        request_id,
        input.prepared.candidate.clone(),
        input.prepared.workspace_id.clone(),
        std::path::PathBuf::from(input.prepared.plan.workspace_root().display_path()),
        SessionId(Uuid::parse_str(&input.prepared.session_id)?),
        TaskId(Uuid::parse_str(&input.prepared.task_id)?),
        zen_agent_domain::ToolCallId(Uuid::parse_str(&input.tool_call_id)?),
        input.provider_tool_call_id.clone(),
        input.completion_mode.clone(),
        expires_at,
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn same_output_binding(
    record: &ScopedApprovalRequestRecord,
    input: &ScopedOutputApprovalHandoffInput,
) -> bool {
    let reusable_allowed = input.prepared.origin == ExecutionOrigin::LocalInteractive
        && input.ingress.allows_reusable();
    record.requested_execution_id == input.prepared.execution_id
        && record.task_id.0.to_string() == input.prepared.task_id
        && record.session_id.0.to_string() == input.prepared.session_id
        && record.turn_id == input.turn_id
        && record.tool_call_id
            == output_approval_tool_call_id(
                &input.tool_call_id,
                input.prepared.candidate.source_execution_id(),
            )
        && record.origin == input.prepared.origin
        && record.tool_name == BROKERED_OUTPUT_TOOL_NAME
        && record.tool_descriptor_digest == brokered_output_tool_descriptor_digest()
        && record.risk_classes == BTreeSet::from([RiskClass::WorkspaceWrite])
        && record.backend == BackendKind::BrokeredInProcess
        && record.execution_plan_digest == *input.prepared.plan.execution_plan_digest()
        && record.policy_revision == BROKERED_OUTPUT_POLICY_REVISION
        && record.candidate_grant_scope_digest
            == reusable_allowed.then(|| {
                input
                    .prepared
                    .reusable_candidate
                    .grant_scope_digest()
                    .clone()
            })
}

fn same_recomputed_binding(
    record: &ScopedApprovalRequestRecord,
    input: &ScopedApprovalHandoffInput,
    origin: ExecutionOrigin,
) -> Result<bool> {
    let (candidate, _) = effective_reusable_candidate(input, origin)?;
    Ok(record.requested_execution_id == *input.plan.execution_id()
        && record.task_id.0.to_string() == input.plan.task_id()
        && record.session_id.0.to_string() == input.plan.session_id()
        && record.turn_id == input.turn_id
        && record.tool_call_id == input.tool_call_id
        && record.origin == origin
        && record.tool_name == input.plan.tool_name()
        && record.tool_descriptor_digest == *input.plan.tool_descriptor_digest()
        && record.risk_classes == *input.plan.risk().classes()
        && record.reason_codes
            == input
                .plan
                .risk()
                .reason_codes()
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>()
        && record.backend == input.plan.backend()
        && record.execution_plan_digest == *input.plan.execution_plan_digest()
        && record.policy_revision == input.plan.policy_revision()
        && record.candidate_grant_scope_digest
            == candidate.map(|grant| grant.grant_scope_digest().clone()))
}

async fn mark_stale_if_possible(
    authority: &dyn ApprovalAuthorityStorePort,
    record: &ScopedApprovalRequestRecord,
    now: OffsetDateTime,
) -> Result<()> {
    if !matches!(
        record.state,
        ApprovalRequestLifecycle::Pending | ApprovalRequestLifecycle::Approved
    ) {
        return Ok(());
    }
    match authority
        .transition_scoped_request(TransitionScopedRequestCommand {
            request_id: record.request_id.clone(),
            expected_state: record.state,
            expected_updated_at: record.updated_at,
            next_state: ApprovalRequestLifecycle::Stale,
            reason_code: "approval.recomputed_facts_drift".to_owned(),
            now,
        })
        .await?
    {
        TransitionScopedRequestOutcome::Transitioned(_)
        | TransitionScopedRequestOutcome::AlreadyApplied(_) => Ok(()),
        TransitionScopedRequestOutcome::Conflict
        | TransitionScopedRequestOutcome::IllegalTransition => {
            bail!("approval.request.stale_transition_conflict")
        }
    }
}

fn scoped_snapshot(record: &ScopedApprovalRequestRecord) -> ScopedApprovalRequestSnapshot {
    ScopedApprovalRequestSnapshot {
        request_id: record.request_id.to_string(),
        task_id: record.task_id.0.to_string(),
        session_id: record.session_id.0.to_string(),
        turn_id: record.turn_id.clone(),
        tool_call_id: record.tool_call_id.clone(),
        state: lifecycle_label(record.state).to_owned(),
        requested_scope: record.requested_scope,
        legal_scopes: record.legal_scopes.clone(),
        safe_action: record.summary.execution_summary.safe_action.clone(),
        execution_plan_digest: record.execution_plan_digest.as_str().to_owned(),
        reason_codes: record.reason_codes.clone(),
    }
}

pub(crate) fn scoped_compatibility_projection(
    record: &ScopedApprovalRequestRecord,
) -> ApprovalRequestSnapshot {
    ApprovalRequestSnapshot {
        approval_request_id: record.request_id.to_string(),
        task_id: record.task_id.0.to_string(),
        session_id: record.session_id.0.to_string(),
        turn_id: Some(record.turn_id.clone()),
        tool_call_id: Some(record.tool_call_id.clone()),
        approval_state: lifecycle_label(record.state).to_owned(),
        requested_action: record.summary.execution_summary.safe_action.clone(),
        reason: record
            .reason_codes
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(","),
        // Expiry transitions do not carry an operator note; surface the stable
        // fail-closed reason so clients show why the request ended.
        resolution_note: record.decision_note.clone().or_else(|| {
            (record.state == ApprovalRequestLifecycle::Expired)
                .then(|| "approval_expired_fail_closed".to_owned())
        }),
        safety_context: None,
        approval_pattern_key: None,
        operator_explanation: Some(record.summary.execution_summary.safe_action.clone()),
        remembered_decision_state: "SCOPED_AUTHORITY".to_owned(),
        sandbox_approval: Some(SandboxApprovalProtocolSnapshot {
            execution_summary: record.summary.execution_summary.clone(),
            reusable_scope_summary: record.summary.reusable_scope_summary.clone(),
            legal_scopes: record.legal_scopes.clone(),
            requested_scope: record.requested_scope,
            effective_scope: record.effective_scope,
            origin: record.origin,
            risks: record
                .risk_classes
                .iter()
                .map(|risk| risk.as_str().to_owned())
                .collect(),
            policy_revision: record.policy_revision.clone(),
            backend: record.backend,
            bounded_attestation: record.execution_plan_digest.as_str().to_owned(),
            expires_at: record
                .expires_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            execution_state: lifecycle_label(record.state).to_ascii_lowercase(),
        }),
        created_at: Some(
            record
                .created_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
        ),
        updated_at: record
            .updated_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        expires_at: Some(
            record
                .expires_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
        ),
        requested_scope: Some(record.requested_scope.as_str().to_owned()),
        effective_scope: record
            .effective_scope
            .map(|scope| scope.as_str().to_owned()),
        policy_revision: Some(record.policy_revision.clone()),
        backend: Some(record.backend.as_str().to_owned()),
        cwd_relative: None,
        classification: None,
        execpolicy_family: None,
        execpolicy_digest: None,
    }
}

fn approval_shape_string(shape: &serde_json::Value, key: &str) -> Option<String> {
    shape
        .get(key)
        .and_then(serde_json::Value::as_str)
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 512
                && !value.chars().any(char::is_control)
        })
        .map(str::to_owned)
}

fn approval_shape_timeout_secs(shape: &serde_json::Value) -> Option<u64> {
    shape
        .get("timeout_secs")
        .and_then(serde_json::Value::as_u64)
        .filter(|value| *value > 0)
}

pub(crate) fn scoped_approval_required_projection(
    record: &ScopedApprovalRequestRecord,
) -> ApprovalRequiredPayload {
    let projection = scoped_compatibility_projection(record);
    let argument_shape = serde_json::from_str::<serde_json::Value>(
        &record.summary.execution_summary.argument_shape_json,
    )
    .unwrap_or(serde_json::Value::Null);
    ApprovalRequiredPayload {
        approval_request_id: projection.approval_request_id,
        task_id: projection.task_id,
        session_id: record.session_id.0.to_string(),
        turn_id: record.turn_id.clone(),
        tool_call_id: record.tool_call_id.clone(),
        approval_state: projection.approval_state,
        expires_at: record
            .expires_at
            .format(&time::format_description::well_known::Rfc3339)
            .ok(),
        requested_action: projection.requested_action,
        reason: projection.reason.clone(),
        command: None,
        path: None,
        workspace_root: None,
        sandbox_profile_name: record.backend.as_str().to_owned(),
        estimated_tool_units: 0,
        risk_reason: projection.reason,
        pattern_key: String::new(),
        operator_explanation: projection.operator_explanation.unwrap_or_default(),
        cwd_relative: approval_shape_string(&argument_shape, "cwd_relative"),
        timeout_secs: approval_shape_timeout_secs(&argument_shape),
        classification: approval_shape_string(&argument_shape, "classification"),
        execpolicy_family: approval_shape_string(&argument_shape, "execpolicy_family"),
        execpolicy_digest: approval_shape_string(&argument_shape, "execpolicy_digest"),
    }
}

pub(crate) fn with_operator_shell_command(
    mut event: ApprovalRequiredPayload,
    command: Option<String>,
) -> ApprovalRequiredPayload {
    let Some(command) = command.filter(|value| {
        !value.is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control)
    }) else {
        return event;
    };
    event.command = Some(command);
    event
}

const PROMPT_REQUEST_ID_NAMESPACE: Uuid = Uuid::from_u128(0x2f7c6b41_8d59_5e04_9c1a_7b3e5d2f8a96);
const PROMPT_TOOL_CALL_ID_NAMESPACE: Uuid = Uuid::from_u128(0x6b1d9e37_2f4c_5a82_b7d0_41e9c6a38f52);
const PROMPT_POLICY_REVISION: &str = "approval-prompt-once-v1";

/// Build the server-authoritative scoped record for an explicit `approval:`
/// prompt. The digest binds the task, turn, and exact requested action; there
/// is no policy binding and the request is Once-only.
fn prompt_request_record(
    session: &zen_agent_domain::SessionRecord,
    task: &zen_agent_domain::TaskRecord,
    requested_action: &str,
    ingress: &TrustedIngressContext,
    now: OffsetDateTime,
    ttl_policy: &ApprovalTtlPolicy,
) -> Result<ScopedApprovalRequestRecord> {
    let requested_action = requested_action.trim();
    if requested_action.is_empty() {
        bail!("approval.prompt.requested_action_empty");
    }
    let origin = ingress
        .origin()
        .unwrap_or(ExecutionOrigin::LocalInteractive);
    let digest_material = format!(
        "v1\n{}\n{}\n{}\n{}",
        session.session_id.0, task.task_id.0, task.turn_id, requested_action
    );
    let execution_plan_digest = zen_agent_domain::domain_digest(
        "zen-agent/approval-prompt-plan/v1",
        digest_material.as_bytes(),
    )?;
    let request_id = ScopedApprovalRequestId::parse(
        &Uuid::new_v5(&PROMPT_REQUEST_ID_NAMESPACE, digest_material.as_bytes()).to_string(),
    )?;
    let tool_call_id =
        Uuid::new_v5(&PROMPT_TOOL_CALL_ID_NAMESPACE, digest_material.as_bytes()).to_string();
    let record = ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id,
        requested_execution_id: zen_agent_domain::ExecutionIdentity::new(),
        task_id: task.task_id.clone(),
        session_id: session.session_id.clone(),
        turn_id: task.turn_id.clone(),
        tool_call_id,
        origin,
        operator_routing_identity: ingress.approval_source().as_str().to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: "approval.prompt".to_owned(),
        tool_descriptor_digest: execution_plan_digest.clone(),
        risk_classes: BTreeSet::from([RiskClass::Read]),
        reason_codes: BTreeSet::from(["approval_prompt".to_owned()]),
        summary: ApprovalPresentationV1::from_exact_binding(
            "approval.prompt",
            &execution_plan_digest,
            None,
        )?,
        backend: BackendKind::BrokeredInProcess,
        execution_plan_digest,
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: BTreeSet::from([ApprovalScope::Once]),
        effective_scope: None,
        policy_revision: PROMPT_POLICY_REVISION.to_owned(),
        state: ApprovalRequestLifecycle::Pending,
        // ACP fail-closed ingress keeps its short confirmation window; other
        // ingress uses the normal request TTL.
        expires_at: if ingress.approval_source()
            == zen_agent_domain::ApprovalSource::AcpV0150FailClosed
        {
            now + Duration::seconds(60)
        } else {
            now + Duration::seconds(ttl_policy.request_ttl_seconds() as i64)
        },
        decision_actor: None,
        decision_note: None,
        created_at: now,
        updated_at: now,
    };
    record.validate(ttl_policy)?;
    Ok(record)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sandbox_execution::tests::output_broker::{
        fixture as output_fixture, ScriptedOutputBroker,
    };
    use crate::sandbox_execution::{
        prepare_brokered_output_approval, BrokeredOutputApprovalContext,
    };
    use sha2::{Digest, Sha256};
    use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteApprovalAuthorityStore};
    use zen_agent_domain::{
        ApprovalRequiredPayload, BrokeredOutputPreview, BrokeredOutputPreviewEntry, CapabilitySet,
        EnvironmentPolicy, ExecutionIdentity, ExecutionMode, MountAccess, MountRule, NetworkMode,
        ProcessOperationKind, ProcessPolicy, ResourceBinding, ResourceIdentity, ResourceLimits,
        RiskAssessment, SandboxControl, SandboxExecutionPlanInput, SandboxRequestIdentity,
        SecurityDigest,
    };

    #[tokio::test]
    async fn current_breaker_epoch_matches_effect_admission_snapshot() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let configured = directory.path().join("authority.db");
        migrate_approval_authority_v0200(&configured).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?,
        );
        let handoff = ScopedApprovalHandoff::new(authority.clone(), ttl);
        let snapshot = authority.load_effect_admission().await?;
        assert_eq!(
            handoff.current_breaker_epoch().await?,
            snapshot.epoch,
            "handoff must surface the live effect-admission epoch"
        );
        Ok(())
    }

    #[test]
    fn scoped_shell_approval_projection_fills_shell_context_fields() -> Result<()> {
        let now = OffsetDateTime::now_utc();
        let digest = zen_agent_domain::SecurityDigest::parse(format!(
            "sha256:{}",
            "2".repeat(64)
        ))?;
        let record_with_shape = |shape: serde_json::Value| -> Result<ScopedApprovalRequestRecord> {
            let summary = ApprovalPresentationV1 {
                schema_revision: 1,
                execution_summary: zen_agent_domain::RedactedApprovalSummary::new(
                    "native.shell.run",
                    shape.to_string(),
                    "[]",
                    "{}",
                    "{}",
                    "{}",
                )?,
                reusable_scope_summary: None,
            };
            Ok(ScopedApprovalRequestRecord {
                trust_binding: None,
                request_id: ScopedApprovalRequestId::parse(&Uuid::new_v4().to_string())?,
                requested_execution_id: zen_agent_domain::ExecutionIdentity::new(),
                task_id: TaskId(Uuid::new_v4()),
                session_id: SessionId(Uuid::new_v4()),
                turn_id: "turn-1".to_owned(),
                tool_call_id: "call-1".to_owned(),
                origin: ExecutionOrigin::LocalInteractive,
                operator_routing_identity: "local-user".to_owned(),
                approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
                target_project_id: None,
                tool_name: "native.shell.run".to_owned(),
                tool_descriptor_digest: digest.clone(),
                risk_classes: [RiskClass::ProcessExecute].into_iter().collect(),
                reason_codes: ["approval.required".to_owned()].into_iter().collect(),
                summary,
                backend: BackendKind::WindowsNative,
                execution_plan_digest: digest.clone(),
                candidate_grant_scope_digest: None,
                candidate_grant_scope_json: None,
                requested_scope: ApprovalScope::Once,
                legal_scopes: [ApprovalScope::Once].into_iter().collect(),
                effective_scope: None,
                policy_revision: "policy-v1".to_owned(),
                state: ApprovalRequestLifecycle::Pending,
                expires_at: now + Duration::minutes(10),
                decision_actor: None,
                decision_note: None,
                created_at: now,
                updated_at: now,
            })
        };
        let record = record_with_shape(serde_json::json!({
            "cwd_relative": "crates/app",
            "classification": "read",
            "timeout_secs": 300,
            "execpolicy_family": "git_read",
            "execpolicy_digest": "sha256:execpolicy"
        }))?;
        let event = scoped_approval_required_projection(&record);
        assert_eq!(event.cwd_relative.as_deref(), Some("crates/app"));
        assert_eq!(event.timeout_secs, Some(300));
        assert_eq!(event.classification.as_deref(), Some("read"));
        assert_eq!(event.execpolicy_family.as_deref(), Some("git_read"));
        assert_eq!(event.execpolicy_digest.as_deref(), Some("sha256:execpolicy"));
        assert_eq!(event.requested_action, "native.shell.run");

        let bare = record_with_shape(serde_json::json!({}))?;
        let bare_event = scoped_approval_required_projection(&bare);
        assert_eq!(bare_event.cwd_relative, None);
        assert_eq!(bare_event.timeout_secs, None);
        assert_eq!(bare_event.classification, None);
        assert_eq!(bare_event.execpolicy_family, None);
        assert_eq!(bare_event.execpolicy_digest, None);
        Ok(())
    }

    #[test]
    fn operator_shell_command_is_shown_only_when_it_is_plain_text() {
        let event = ApprovalRequiredPayload {
            approval_request_id: "request-1".to_owned(),
            task_id: "task-1".to_owned(),
            session_id: "session-1".to_owned(),
            turn_id: "turn-1".to_owned(),
            tool_call_id: "call-1".to_owned(),
            approval_state: "PENDING".to_owned(),
            expires_at: None,
            requested_action: "native.shell.run".to_owned(),
            reason: "sandbox.opaque_shell".to_owned(),
            command: None,
            path: None,
            workspace_root: None,
            sandbox_profile_name: "docker".to_owned(),
            estimated_tool_units: 0,
            risk_reason: "sandbox.opaque_shell".to_owned(),
            pattern_key: String::new(),
            operator_explanation: "native.shell.run".to_owned(),
            cwd_relative: None,
            timeout_secs: None,
            classification: None,
            execpolicy_family: None,
            execpolicy_digest: None,
        };
        let shown =
            with_operator_shell_command(event.clone(), Some("python3 guess_number.py".to_owned()));
        assert_eq!(shown.requested_action, "native.shell.run");
        assert_eq!(shown.command.as_deref(), Some("python3 guess_number.py"));
        let hidden =
            with_operator_shell_command(event, Some("python3\nguess_number.py".to_owned()));
        assert!(hidden.command.is_none());
    }

    #[test]
    fn output_approval_call_id_is_distinct_stable_and_source_bound() {
        let source_a = ExecutionIdentity::new();
        let source_b = ExecutionIdentity::new();
        let first = output_approval_tool_call_id("provider-call-p", &source_a);
        assert_ne!(first, "provider-call-p");
        assert_eq!(
            first,
            output_approval_tool_call_id("provider-call-p", &source_a)
        );
        assert_ne!(
            first,
            output_approval_tool_call_id("provider-call-p", &source_b)
        );
        assert_ne!(first, output_approval_tool_call_id("another-p", &source_a));
    }

    #[test]
    fn compatibility_scope_selection_is_least_privilege_and_never_implies_session() {
        let exact_legal = BTreeSet::from([ApprovalScope::Once, ApprovalScope::ExactRule]);
        let session_legal = BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]);

        assert_eq!(
            select_approval_scope(None, false, &exact_legal).unwrap(),
            ApprovalScope::Once
        );
        assert_eq!(
            select_approval_scope(None, true, &exact_legal).unwrap(),
            ApprovalScope::ExactRule
        );
        assert_eq!(
            select_approval_scope(None, true, &session_legal).unwrap(),
            ApprovalScope::Once
        );
        assert_eq!(
            select_approval_scope(Some(ApprovalScope::Session), false, &session_legal).unwrap(),
            ApprovalScope::Session
        );
        assert!(select_approval_scope(Some(ApprovalScope::Session), true, &session_legal).is_err());
        assert!(
            select_approval_scope(Some(ApprovalScope::ExactRule), false, &session_legal).is_err()
        );
    }

    fn digest(fill: char) -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
    }

    fn bytes_digest(bytes: &[u8]) -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
    }

    fn backend_binding(
        backend: BackendKind,
        path: &str,
        fill: char,
        file_id: u128,
    ) -> ResourceBinding {
        let identity = match backend {
            BackendKind::WindowsNative => {
                ResourceIdentity::windows(42, format!("{file_id:032x}"), None, Some(digest(fill)))
                    .unwrap()
            }
            BackendKind::LinuxNative => {
                ResourceIdentity::linux(1, 8, 1, file_id as u64, Some(digest(fill))).unwrap()
            }
            _ => ResourceIdentity::snapshot(digest(fill)).unwrap(),
        };
        ResourceBinding::new(path, identity).unwrap()
    }

    fn controls(backend: BackendKind) -> CapabilitySet {
        let mut controls = vec![
            SandboxControl::FilesystemPolicy,
            SandboxControl::NetworkIsolation,
            SandboxControl::EnvironmentAllowlist,
            SandboxControl::SuspendedStart,
            SandboxControl::ProcessTreeContainment,
            SandboxControl::CpuLimit,
            SandboxControl::MemoryLimit,
            SandboxControl::PidsLimit,
            SandboxControl::DiskLimit,
            SandboxControl::WritableLayerLimit,
            SandboxControl::ScratchLimit,
            SandboxControl::WallClockLimit,
            SandboxControl::InputLimit,
            SandboxControl::OutputLimit,
            SandboxControl::ResourceIdentity,
        ];
        match backend {
            BackendKind::Docker => controls.extend([
                SandboxControl::ReadOnlyRoot,
                SandboxControl::NoNewPrivileges,
                SandboxControl::RunAsNonRoot,
            ]),
            BackendKind::WindowsNative => controls.push(SandboxControl::RestrictedIdentity),
            BackendKind::LinuxNative => controls.extend([
                SandboxControl::NoNewPrivileges,
                SandboxControl::RunAsNonRoot,
            ]),
            _ => {}
        }
        CapabilitySet::new(controls)
    }

    pub(crate) fn plan(
        execution_id: ExecutionIdentity,
        origin: ExecutionOrigin,
        backend: BackendKind,
        normalized_fill: char,
        risks: impl IntoIterator<Item = RiskClass>,
    ) -> Arc<SandboxExecutionPlan> {
        plan_with_process(
            execution_id,
            origin,
            backend,
            normalized_fill,
            risks,
            ProcessOperationKind::OpaqueShell,
            ApprovalMode::ApproveOnce,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn plan_with_process(
        execution_id: ExecutionIdentity,
        origin: ExecutionOrigin,
        backend: BackendKind,
        normalized_fill: char,
        risks: impl IntoIterator<Item = RiskClass>,
        operation: ProcessOperationKind,
        approval_mode: ApprovalMode,
    ) -> Arc<SandboxExecutionPlan> {
        let argv = ["/usr/bin/tool", "check"];
        Arc::new(
            SandboxExecutionPlan::new(SandboxExecutionPlanInput {
                execution_id,
                schema_revision: 1,
                policy_revision: "policy-v1".to_owned(),
                workspace_id: "workspace-1".to_owned(),
                session_id: "550e8400-e29b-41d4-a716-446655440002".to_owned(),
                task_id: "550e8400-e29b-41d4-a716-446655440003".to_owned(),
                origin,
                tool_name: "native.shell.run".to_owned(),
                tool_descriptor_digest: digest('1'),
                backend,
                backend_version: "verified-v1".to_owned(),
                backend_attestation_digest: digest('9'),
                authorization_root: backend_binding(backend, "/workspace", 'a', 1),
                working_directory: backend_binding(backend, "/workspace/src", 'b', 2),
                executable: backend_binding(backend, "/usr/bin/tool", 'c', 3),
                inputs: vec![],
                request_identity: SandboxRequestIdentity::from_normalized(
                    &argv,
                    bytes_digest(&[]),
                    0,
                )
                .unwrap(),
                mounts: vec![MountRule::new(
                    backend_binding(backend, "/workspace", 'a', 1),
                    "/workspace",
                    MountAccess::ReadOnly,
                    None,
                    None,
                )
                .unwrap()],
                network: NetworkMode::None,
                environment: EnvironmentPolicy::empty(),
                environment_values: std::collections::BTreeMap::new(),
                resources: ResourceLimits::bounded_defaults(),
                process: ProcessPolicy {
                    operation,
                    mode: ExecutionMode::OneShot,
                    allow_children: true,
                    kill_process_tree: true,
                },
                process_session_ttl_seconds: None,
                normalized_action_digest: digest(normalized_fill),
                risk: RiskAssessment::new(risks, ["approval.required"]).unwrap(),
                approval_mode,
                legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
                required_controls: controls(backend),
            })
            .unwrap(),
        )
    }

    pub(crate) fn input(
        plan: Arc<SandboxExecutionPlan>,
        now: OffsetDateTime,
    ) -> ScopedApprovalHandoffInput {
        let exec = SandboxExecRequest::new(
            vec!["/usr/bin/tool".to_owned(), "check".to_owned()],
            Vec::new(),
            65_536,
        )
        .unwrap();
        ScopedApprovalHandoffInput {
            ingress: TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:50051".parse().unwrap(),
                Some("127.0.0.1:50052".parse().unwrap()),
            )
            .unwrap(),
            plan,
            exec,
            staging_spec: None,
            turn_id: "turn-1".to_owned(),
            tool_call_id: "call-1".to_owned(),
            input_json: "{}".to_owned(),
            completion_mode: "tool_prompt".to_owned(),
            sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
            estimated_tool_units: 1,
            execution_summary_override: None,
            reusable_candidate: None,
            reusable_coverage: None,
            now,
        }
    }

    #[tokio::test]
    async fn scoped_insert_is_single_idempotent_and_drift_becomes_stale() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let configured = directory.path().join("authority.db");
        let outcome = migrate_approval_authority_v0200(&configured).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?,
        );
        let handoff = ScopedApprovalHandoff::new(authority.clone(), ttl);
        let now = OffsetDateTime::now_utc();
        let execution_id = ExecutionIdentity::new();
        let exact = plan(
            execution_id.clone(),
            ExecutionOrigin::LocalInteractive,
            BackendKind::Docker,
            '2',
            [RiskClass::ProcessExecute],
        );
        let exact_digest = exact.execution_plan_digest().clone();
        let request_id = match handoff.admit(input(exact.clone(), now)).await? {
            ScopedApprovalAdmission::Waiting(snapshot) => snapshot.request_id,
            ScopedApprovalAdmission::Reusable(_) => bail!("unexpected reusable admission"),
        };
        match handoff
            .admit(input(exact.clone(), now + Duration::seconds(1)))
            .await?
        {
            ScopedApprovalAdmission::Waiting(snapshot) => {
                assert_eq!(snapshot.request_id, request_id)
            }
            ScopedApprovalAdmission::Reusable(_) => bail!("unexpected reusable admission"),
        }
        let pool =
            sqlx::SqlitePool::connect(&format!("sqlite://{}", outcome.database_path.display()))
                .await?;
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM scoped_approval_requests_v1")
                .fetch_one(&pool)
                .await?,
            1
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM approval_requests")
                .fetch_one(&pool)
                .await?,
            0
        );
        let projection = handoff.get_projection(&request_id).await?.unwrap();
        assert!(!projection.requested_action.contains("/workspace"));
        let event = handoff
            .approval_required_projection(&request_id)
            .await?
            .unwrap();
        assert!(event.command.is_none());
        assert!(event.path.is_none());
        assert!(event.workspace_root.is_none());
        assert_eq!(event.requested_action, "native.shell.run");
        assert!(!event.requested_action.contains("/workspace"));

        let pending = authority
            .get_scoped_request(&ScopedApprovalRequestId::parse(&request_id)?)
            .await?
            .unwrap();
        let decided = handoff
            .decide_once(
                &pending,
                ApprovalDecision::Approve,
                TrustedIngressContext::local_loopback_control_plane(
                    "127.0.0.1:50051".parse().unwrap(),
                    Some("127.0.0.1:50052".parse().unwrap()),
                )?,
                SessionAuthorityRestriction::Restricted(ExecutionOrigin::Acp),
                "approve from restricted session".to_owned(),
                now + Duration::seconds(2),
            )
            .await?;
        assert!(matches!(
            decided,
            DecideScopedApprovalOutcome::Resolved(ref record)
                if record.effective_scope == Some(ApprovalScope::Once)
        ));
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM approval_grants_v1")
                .fetch_one(&pool)
                .await?,
            0
        );
        match handoff
            .resume_registered(&request_id, now + Duration::seconds(3))
            .await
        {
            Ok(continuation) => {
                assert!(matches!(
                    continuation.authority(),
                    ExecutionAuthority::Once { .. }
                ));
                assert!(continuation.reusable_coverage().is_none());
                assert_eq!(continuation.plan().execution_plan_digest(), &exact_digest);
            }
            Err(error) => bail!("approved once must resume opaquely: {error}"),
        }
        assert!(handoff
            .resume_registered(&request_id, now + Duration::seconds(3))
            .await
            .is_err());

        let drifted = plan(
            execution_id,
            ExecutionOrigin::LocalInteractive,
            BackendKind::Docker,
            '3',
            [RiskClass::ProcessExecute],
        );
        assert!(handoff
            .admit(input(drifted, now + Duration::seconds(4)))
            .await
            .is_err());
        assert_eq!(
            authority
                .get_scoped_request(&ScopedApprovalRequestId::parse(&request_id)?)
                .await?
                .unwrap()
                .state,
            ApprovalRequestLifecycle::Stale
        );
        Ok(())
    }

    #[tokio::test]
    async fn elevation_and_non_docker_acp_are_denied_before_insert() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let configured = directory.path().join("authority.db");
        let outcome = migrate_approval_authority_v0200(&configured).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?,
        );
        let handoff = ScopedApprovalHandoff::new(authority, ttl);
        let now = OffsetDateTime::now_utc();
        let elevated = plan(
            ExecutionIdentity::new(),
            ExecutionOrigin::LocalInteractive,
            BackendKind::Docker,
            '2',
            [RiskClass::ProcessExecute, RiskClass::HostElevation],
        );
        assert!(handoff.admit(input(elevated, now)).await.is_err());

        let acp = plan_with_process(
            ExecutionIdentity::new(),
            ExecutionOrigin::Acp,
            BackendKind::WindowsNative,
            '2',
            [RiskClass::ProcessExecute],
            ProcessOperationKind::ManagedRuntimeVersionProbe,
            ApprovalMode::ApproveOnce,
        );
        let mut acp_input = input(acp, now);
        acp_input.ingress = TrustedIngressContext::acp_bridge();
        assert!(handoff.admit(acp_input).await.is_err());

        let pool =
            sqlx::SqlitePool::connect(&format!("sqlite://{}", outcome.database_path.display()))
                .await?;
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM scoped_approval_requests_v1")
                .fetch_one(&pool)
                .await?,
            0
        );
        Ok(())
    }

    #[tokio::test]
    async fn pending_output_approval_recomputes_after_restart_and_resumes_once() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let configured = directory.path().join("authority.db");
        migrate_approval_authority_v0200(&configured).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?,
        );
        let now = OffsetDateTime::now_utc();
        let request = output_fixture();
        let preview = BrokeredOutputPreview::new(
            &request.candidate,
            vec![BrokeredOutputPreviewEntry::new(
                "result.txt".to_owned(),
                digest('c'),
                64,
            )?],
        )?;
        let broker = ScriptedOutputBroker::new(Vec::new())
            .with_previews(vec![Ok(preview)])
            .with_plans(vec![Ok(request.plan.clone())]);
        let prepared = prepare_brokered_output_approval(
            broker,
            request.candidate,
            BrokeredOutputApprovalContext {
                workspace_id: "workspace-a".to_owned(),
                workspace_root: "/workspace".into(),
                session_id: "550e8400-e29b-41d4-a716-446655440002".to_owned(),
                task_id: "550e8400-e29b-41d4-a716-446655440003".to_owned(),
                origin: ExecutionOrigin::LocalInteractive,
                ttl_policy: ttl.clone(),
                expected_breaker_epoch: 0,
                cancellation: tokio_util::sync::CancellationToken::new(),
                now,
            },
        )
        .await?;
        let ingress = || {
            TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:50051".parse().unwrap(),
                Some("127.0.0.1:50052".parse().unwrap()),
            )
            .unwrap()
        };
        let process_call_id = Uuid::new_v4().to_string();
        let admission = |prepared| ScopedOutputApprovalHandoffInput {
            ingress: ingress(),
            prepared,
            turn_id: "turn-output".to_owned(),
            tool_call_id: process_call_id.clone(),
            provider_tool_call_id: Some("provider-output".to_owned()),
            completion_mode: "model_turn_loop".to_owned(),
            now,
        };
        let first_handoff = ScopedApprovalHandoff::new(authority.clone(), ttl.clone());
        let request_id = match first_handoff
            .admit_brokered_output(admission(prepared.clone()))
            .await?
        {
            ScopedOutputApprovalAdmission::Waiting(snapshot) => snapshot.request_id,
            ScopedOutputApprovalAdmission::Authorized(_) => bail!("unexpected authority"),
        };

        let restarted_handoff = ScopedApprovalHandoff::new(authority.clone(), ttl);
        match restarted_handoff
            .admit_brokered_output(admission(prepared.clone()))
            .await?
        {
            ScopedOutputApprovalAdmission::Waiting(snapshot) => {
                assert_eq!(snapshot.request_id, request_id)
            }
            ScopedOutputApprovalAdmission::Authorized(_) => bail!("unexpected authority"),
        }
        let pending = authority
            .get_scoped_request(&ScopedApprovalRequestId::parse(&request_id)?)
            .await?
            .unwrap();
        assert_ne!(pending.tool_call_id, process_call_id);
        assert_eq!(
            pending.tool_call_id,
            output_approval_tool_call_id(
                &process_call_id,
                prepared.candidate.source_execution_id(),
            )
        );
        restarted_handoff
            .decide_once(
                &pending,
                ApprovalDecision::Approve,
                ingress(),
                SessionAuthorityRestriction::LocalCapable,
                "approve output".to_owned(),
                now + Duration::seconds(1),
            )
            .await?;
        let approved = authority
            .get_scoped_request(&ScopedApprovalRequestId::parse(&request_id)?)
            .await?
            .unwrap();
        assert!(approved.candidate_grant_scope_digest.is_some());
        let resumed = restarted_handoff
            .resume_brokered_output(&approved, prepared.clone(), now + Duration::seconds(2))
            .await?;
        resumed
            .validate_approved_authority(authority.as_ref(), now + Duration::seconds(2))
            .await
            .map_err(|error| anyhow::anyhow!("approved Once output was rejected: {error}"))?;
        assert!(matches!(
            resumed.authority,
            ExecutionAuthority::Once { request_id: approved_id } if approved_id == approved.request_id
        ));
        assert_eq!(
            resumed.plan.execution_plan_digest(),
            &approved.execution_plan_digest
        );
        match restarted_handoff
            .admit_brokered_output(ScopedOutputApprovalHandoffInput {
                now: now + Duration::seconds(2),
                ..admission(prepared)
            })
            .await?
        {
            ScopedOutputApprovalAdmission::Authorized(request) => {
                assert!(matches!(request.authority, ExecutionAuthority::Once { .. }));
                assert!(request.reusable_coverage.is_none());
            }
            ScopedOutputApprovalAdmission::Waiting(_) => bail!("approved output did not resume"),
        }
        Ok(())
    }

    #[tokio::test]
    async fn t6_crash_after_approval_before_execution_recovers_durably_without_in_memory_state(
    ) -> Result<()> {
        let directory = tempfile::tempdir()?;
        let configured = directory.path().join("authority.db");
        migrate_approval_authority_v0200(&configured).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority_before = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?,
        );
        let handoff_before = ScopedApprovalHandoff::new(authority_before.clone(), ttl.clone());
        let now = OffsetDateTime::now_utc();
        let execution_id = ExecutionIdentity::new();
        let exact = plan(
            execution_id,
            ExecutionOrigin::LocalInteractive,
            BackendKind::Docker,
            '2',
            [RiskClass::ProcessExecute],
        );
        let expected_digest = exact.execution_plan_digest().clone();
        let request_id = match handoff_before.admit(input(exact, now)).await? {
            ScopedApprovalAdmission::Waiting(snapshot) => snapshot.request_id,
            ScopedApprovalAdmission::Reusable(_) => bail!("unexpected reusable admission"),
        };
        let pending = authority_before
            .get_scoped_request(&ScopedApprovalRequestId::parse(&request_id)?)
            .await?
            .unwrap();
        handoff_before
            .decide_once(
                &pending,
                ApprovalDecision::Approve,
                TrustedIngressContext::local_loopback_control_plane(
                    "127.0.0.1:50051".parse().unwrap(),
                    Some("127.0.0.1:50052".parse().unwrap()),
                )?,
                SessionAuthorityRestriction::LocalCapable,
                "approve before simulated crash".to_owned(),
                now + Duration::seconds(1),
            )
            .await?;

        // Simulate complete process crash & restart: drop old handoff and SQLite pool.
        drop(handoff_before);
        drop(authority_before);

        let authority_after = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?,
        );
        let handoff_after = ScopedApprovalHandoff::new(authority_after, ttl);
        let recovered = handoff_after
            .resume_registered(&request_id, now + Duration::seconds(2))
            .await?;
        assert_eq!(recovered.plan().execution_plan_digest(), &expected_digest);
        assert!(matches!(
            recovered.authority(),
            ExecutionAuthority::Once { .. }
        ));
        // Second resume fails closed because the one-shot continuation was retired.
        assert!(handoff_after
            .resume_registered(&request_id, now + Duration::seconds(3))
            .await
            .is_err());
        Ok(())
    }

    #[tokio::test]
    async fn t6_crash_before_execution_rebuilds_ephemeral_staging_or_cancels_on_drift() -> Result<()>
    {
        use crate::app::opaque_shell_admission::{prepare_opaque_shell, OpaqueShellBuildContext};
        use zen_agent_domain::SandboxAttestation;

        let directory = tempfile::tempdir()?;
        let workspace = directory.path().join("workspace");
        std::fs::create_dir_all(&workspace)?;
        std::fs::write(workspace.join("hello.txt"), "v1-content")?;

        let configured = directory.path().join("authority.db");
        migrate_approval_authority_v0200(&configured).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?,
        );
        let attestation = SandboxAttestation::new(
            BackendKind::Docker,
            "docker-test-27.0".to_owned(),
            controls(BackendKind::Docker),
            Some(digest('9')),
            zen_agent_domain::BackendGeneration::new(1)?,
            Vec::new(),
        )?;
        let now = OffsetDateTime::now_utc();
        let make_shell = |task_id: &str| {
            prepare_opaque_shell(
                r#"{"command":"cat hello.txt"}"#,
                OpaqueShellBuildContext {
                    workspace_id: "ws-opaque".to_owned(),
                    session_id: "550e8400-e29b-41d4-a716-446655440002".to_owned(),
                    task_id: task_id.to_owned(),
                    authorization_root: workspace.clone(),
                    origin: ExecutionOrigin::LocalInteractive,
                    attestation: attestation.clone(),
                    execpolicy: None,
                    ttl_policy: ttl.clone(),
                    now,
                    path_probe: None,
                    team_enforced: false,
                },
            )
        };

        // 1. Safe rebuild path: crash deletes ephemeral staging dir, workspace unchanged -> rebuilds & resumes!
        let handoff1 = ScopedApprovalHandoff::new(authority.clone(), ttl.clone());
        let prepared1 = make_shell("550e8400-e29b-41d4-a716-446655440010")?;
        let staging_dir1 = prepared1
            .staging_spec
            .as_ref()
            .expect("docker staging spec")
            .staging_dir_path
            .clone();
        let expected_digest1 = prepared1.plan.execution_plan_digest().clone();
        let mut req_input1 = input(prepared1.plan, now);
        req_input1.exec = prepared1.exec;
        req_input1.staging_spec = prepared1.staging_spec;
        req_input1.input_json = r#"{"command":"cat hello.txt"}"#.to_owned();
        let req_id1 = match handoff1.admit(req_input1).await? {
            ScopedApprovalAdmission::Waiting(s) => s.request_id,
            _ => bail!("expected waiting"),
        };
        let pending1 = authority
            .get_scoped_request(&ScopedApprovalRequestId::parse(&req_id1)?)
            .await?
            .unwrap();
        handoff1
            .decide_once(
                &pending1,
                ApprovalDecision::Approve,
                TrustedIngressContext::local_loopback_control_plane(
                    "127.0.0.1:50051".parse().unwrap(),
                    Some("127.0.0.1:50052".parse().unwrap()),
                )?,
                SessionAuthorityRestriction::LocalCapable,
                "approve shell 1".to_owned(),
                now + Duration::seconds(1),
            )
            .await?;
        // Drop handoff + original TempDir -> staging dir is gone on disk!
        drop(handoff1);
        drop(prepared1.staging);
        assert!(
            !staging_dir1.exists(),
            "ephemeral staging must be gone after crash"
        );

        let handoff_restarted = ScopedApprovalHandoff::new(authority.clone(), ttl.clone());
        let recovered1 = handoff_restarted
            .resume_registered(&req_id1, now + Duration::seconds(2))
            .await?;
        assert_eq!(recovered1.plan().execution_plan_digest(), &expected_digest1);
        assert!(
            staging_dir1.exists(),
            "recovery must rebuild ephemeral staging directory"
        );
        drop(recovered1);

        // 2. Drift path: crash deletes ephemeral staging dir AND workspace file mutates -> cancels (Stale) & refuses!
        let prepared2 = make_shell("550e8400-e29b-41d4-a716-446655440011")?;
        let staging_dir2 = prepared2
            .staging_spec
            .as_ref()
            .expect("docker staging spec")
            .staging_dir_path
            .clone();
        let mut req_input2 = input(prepared2.plan, now);
        req_input2.exec = prepared2.exec;
        req_input2.staging_spec = prepared2.staging_spec;
        req_input2.turn_id = "turn-2".to_owned();
        req_input2.tool_call_id = "call-2".to_owned();
        req_input2.input_json = r#"{"command":"cat hello.txt"}"#.to_owned();
        let req_id2 = match handoff_restarted.admit(req_input2).await? {
            ScopedApprovalAdmission::Waiting(s) => s.request_id,
            _ => bail!("expected waiting"),
        };
        let pending2 = authority
            .get_scoped_request(&ScopedApprovalRequestId::parse(&req_id2)?)
            .await?
            .unwrap();
        handoff_restarted
            .decide_once(
                &pending2,
                ApprovalDecision::Approve,
                TrustedIngressContext::local_loopback_control_plane(
                    "127.0.0.1:50051".parse().unwrap(),
                    Some("127.0.0.1:50052".parse().unwrap()),
                )?,
                SessionAuthorityRestriction::LocalCapable,
                "approve shell 2".to_owned(),
                now + Duration::seconds(3),
            )
            .await?;
        drop(prepared2.staging);
        assert!(!staging_dir2.exists());
        // Mutate workspace file before recovery!
        std::fs::write(workspace.join("hello.txt"), "DRIFTED-CONTENT")?;

        let err = handoff_restarted
            .resume_registered(&req_id2, now + Duration::seconds(4))
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("approval.recovery.rebuild_failed_rerequest_required"),
            "unexpected error: {err}"
        );
        let after2 = authority
            .get_scoped_request(&ScopedApprovalRequestId::parse(&req_id2)?)
            .await?
            .unwrap();
        assert_eq!(after2.state, ApprovalRequestLifecycle::Stale);
        assert!(!staging_dir2.exists());
        Ok(())
    }

    #[tokio::test]
    async fn t6_crash_during_execution_with_unknown_effect_refuses_blind_replay() -> Result<()> {
        use crate::app::opaque_shell_admission::{prepare_opaque_shell, OpaqueShellBuildContext};
        use zen_agent_domain::{
            LeaseNonce, LeaseOwnerToken, PreparedResourceBinding, PreparedSandboxEvidence,
            SandboxArtifactIdentity, SandboxAttestation, SandboxLeaseId, SandboxPrepareRequest,
        };
        use zen_agent_ports::{
            AdvanceExecutionCommand, BeginExecutionIntentCommand, BeginExecutionIntentOutcome,
        };

        let directory = tempfile::tempdir()?;
        let workspace = directory.path().join("workspace");
        std::fs::create_dir_all(&workspace)?;
        std::fs::write(workspace.join("hello.txt"), "hello")?;
        let configured = directory.path().join("authority.db");
        migrate_approval_authority_v0200(&configured).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?,
        );
        let now = OffsetDateTime::now_utc();
        authority.verify_startup_audit_health(0, now).await?;
        let attestation = SandboxAttestation::new(
            BackendKind::Docker,
            "docker-test-27.0".to_owned(),
            controls(BackendKind::Docker),
            Some(digest('9')),
            zen_agent_domain::BackendGeneration::new(1)?,
            Vec::new(),
        )?;
        let prepared_shell = prepare_opaque_shell(
            r#"{"command":"cat hello.txt"}"#,
            OpaqueShellBuildContext {
                workspace_id: "ws-opaque".to_owned(),
                session_id: "550e8400-e29b-41d4-a716-446655440002".to_owned(),
                task_id: "550e8400-e29b-41d4-a716-446655440012".to_owned(),
                authorization_root: workspace,
                origin: ExecutionOrigin::LocalInteractive,
                attestation: attestation.clone(),
                execpolicy: None,
                ttl_policy: ttl.clone(),
                now,
                path_probe: None,
                team_enforced: false,
            },
        )?;
        let exact = prepared_shell.plan;
        let execution_id = exact.execution_id().clone();
        let handoff = ScopedApprovalHandoff::new(authority.clone(), ttl.clone());
        let mut req_input = input(exact.clone(), now);
        req_input.exec = prepared_shell.exec;
        req_input.staging_spec = prepared_shell.staging_spec;
        req_input.input_json = r#"{"command":"cat hello.txt"}"#.to_owned();
        let request_id = match handoff.admit(req_input).await? {
            ScopedApprovalAdmission::Waiting(s) => s.request_id,
            _ => bail!("expected waiting"),
        };
        let parsed_id = ScopedApprovalRequestId::parse(&request_id)?;
        let pending = authority.get_scoped_request(&parsed_id).await?.unwrap();
        handoff
            .decide_once(
                &pending,
                ApprovalDecision::Approve,
                TrustedIngressContext::local_loopback_control_plane(
                    "127.0.0.1:50051".parse().unwrap(),
                    Some("127.0.0.1:50052".parse().unwrap()),
                )?,
                SessionAuthorityRestriction::LocalCapable,
                "approve".to_owned(),
                now + Duration::seconds(1),
            )
            .await?;

        // Record execution intent -> Prepared -> Starting (simulating crash right during activation!)
        let BeginExecutionIntentOutcome::Created(intent) = authority
            .begin_execution_intent(BeginExecutionIntentCommand {
                trusted_actor: None,
                authority: ExecutionAuthority::Once {
                    request_id: parsed_id.clone(),
                },
                execution_id: execution_id.clone(),
                effect_kind: ExecutionEffectKind::SandboxProcess,
                execution_plan_digest: exact.execution_plan_digest().clone(),
                expected_grant_scope_digest: None,
                reusable_coverage: None,
                lease_nonce: LeaseNonce::parse("a".repeat(32))?,
                owner_token: LeaseOwnerToken::parse("b".repeat(32))?,
                expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
                ttl_policy: ttl.clone(),
                now: now + Duration::seconds(2),
            })
            .await?
        else {
            bail!("expected created intent");
        };
        let prepare_req = SandboxPrepareRequest::new(
            SandboxLeaseId::new(),
            intent.lease_nonce.clone(),
            intent.owner_token.clone(),
        );
        let prepared_resources = exact
            .approved_resource_bindings()
            .into_iter()
            .enumerate()
            .map(|(i, binding)| {
                PreparedResourceBinding::new(binding.clone(), format!("handle-{i}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let prepared_evidence = PreparedSandboxEvidence::new(
            &exact,
            &attestation,
            prepare_req,
            SandboxArtifactIdentity::parse(format!("docker-container:{execution_id}"))?,
            Vec::new(),
            prepared_resources,
        )?
        .persistence_record()?;
        let prepared = match authority
            .advance_execution(AdvanceExecutionCommand {
                execution_id: execution_id.clone(),
                expected_state: ExecutionAuditState::Intent,
                expected_revision: intent.state_revision,
                next_state: ExecutionAuditState::Prepared,
                prepared_evidence: Some(prepared_evidence),
                reason_code: None,
                activation_admission_epoch: None,
                now: now + Duration::seconds(3),
            })
            .await?
        {
            zen_agent_ports::AdvanceExecutionOutcome::Advanced(rec) => rec,
            other => bail!("expected prepared: {other:?}"),
        };
        let epoch = authority.load_effect_admission().await?.epoch;
        authority
            .advance_execution(AdvanceExecutionCommand {
                execution_id,
                expected_state: ExecutionAuditState::Prepared,
                expected_revision: prepared.state_revision,
                next_state: ExecutionAuditState::Starting,
                prepared_evidence: None,
                reason_code: None,
                activation_admission_epoch: Some(epoch),
                now: now + Duration::seconds(4),
            })
            .await?;

        // Restarted handoff MUST refuse blind replay when effect is unknown (Starting)
        let restarted = ScopedApprovalHandoff::new(authority, ttl);
        let err = restarted
            .resume_registered(&request_id, now + Duration::seconds(5))
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("approval.recovery.execution_effect_unknown"),
            "expected execution_effect_unknown, got {err}"
        );
        Ok(())
    }
}
