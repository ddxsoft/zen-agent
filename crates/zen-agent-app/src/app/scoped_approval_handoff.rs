//! Single v0.20 product handoff into the scoped approval authority.
//!
//! This module is intentionally crate-private. Protocol DTOs must not be able
//! to manufacture an origin, execution backend, risk assessment, plan digest,
//! or reusable authority candidate.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::{Arc, Mutex},
};

use anyhow::{anyhow, bail, ensure, Result};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalMode, ApprovalPresentationV1, ApprovalRequestLifecycle, ApprovalRequiredPayload,
    ApprovalScope, ApprovalTtlPolicy, BackendKind, ExecutionOrigin, GrantCoverage,
    GrantCoverageRequest, GrantScope, RiskClass, SandboxExecRequest, SandboxExecutionPlan,
    ScopedApprovalRequestId, ScopedApprovalRequestRecord, SessionAuthorityRestriction, SessionId,
    TaskId,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, CreateScopedApprovalOutcome,
    DecideScopedApprovalCommand, DecideScopedApprovalOutcome, ExecutionAuthority,
    ReusableGrantOutcome, ReusableGrantQuery, TransitionScopedRequestCommand,
    TransitionScopedRequestOutcome,
};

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

#[derive(Clone)]
pub(crate) struct ScopedApprovalHandoff {
    authority: Arc<dyn ApprovalAuthorityStorePort>,
    ttl_policy: ApprovalTtlPolicy,
    pending: Arc<Mutex<BTreeMap<String, ScopedApprovalHandoffInput>>>,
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
    pub turn_id: String,
    pub tool_call_id: String,
    pub input_json: String,
    pub completion_mode: String,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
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
    pub(crate) fn new(
        authority: Arc<dyn ApprovalAuthorityStorePort>,
        ttl_policy: ApprovalTtlPolicy,
    ) -> Self {
        Self {
            authority,
            ttl_policy,
            pending: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub(crate) fn ttl_policy(&self) -> &ApprovalTtlPolicy {
        &self.ttl_policy
    }

    pub(crate) async fn admit(
        &self,
        input: ScopedApprovalHandoffInput,
    ) -> Result<ScopedApprovalAdmission> {
        let origin = validate_server_facts(&input)?;
        let request_id = deterministic_request_id(&input);
        self.pending
            .lock()
            .map_err(|_| anyhow!("approval.continuation_registry_unavailable"))?
            .insert(request_id.to_string(), input.clone());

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
                    return Ok(ScopedApprovalAdmission::Reusable(
                        PreparedSandboxContinuation {
                            plan: input.plan.clone(),
                            exec: input.exec.clone(),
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

        let legal_scopes = if candidate.is_some() {
            BTreeSet::from([
                ApprovalScope::Once,
                candidate.as_ref().expect("checked").scope(),
            ])
        } else {
            BTreeSet::from([ApprovalScope::Once])
        };
        let request = ScopedApprovalRequestRecord {
            request_id,
            requested_execution_id: input.plan.execution_id().clone(),
            task_id: TaskId(Uuid::parse_str(input.plan.task_id())?),
            session_id: SessionId(Uuid::parse_str(input.plan.session_id())?),
            turn_id: input.turn_id.clone(),
            tool_call_id: input.tool_call_id.clone(),
            origin,
            operator_routing_identity: origin.as_str().to_owned(),
            tool_name: input.plan.tool_name().to_owned(),
            tool_descriptor_digest: input.plan.tool_descriptor_digest().clone(),
            risk_classes: input.plan.risk().classes().clone(),
            reason_codes: input.plan.risk().reason_codes().iter().cloned().collect(),
            summary: ApprovalPresentationV1::from_exact_binding(
                input.plan.tool_name(),
                input.plan.execution_plan_digest(),
                candidate,
            )?,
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
            expires_at: input.now + Duration::seconds(self.ttl_policy.request_ttl_seconds() as i64),
            decision_actor: None,
            decision_note: None,
            created_at: input.now,
            updated_at: input.now,
        };
        match self.authority.create_scoped_request(request).await? {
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
    pub(crate) async fn admit_brokered_output(
        &self,
        input: ScopedOutputApprovalHandoffInput,
    ) -> Result<ScopedOutputApprovalAdmission> {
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
            if !same_output_binding(&existing, &input) {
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
        let request = ScopedApprovalRequestRecord {
            request_id,
            requested_execution_id: input.prepared.execution_id.clone(),
            task_id: TaskId(Uuid::parse_str(&input.prepared.task_id)?),
            session_id: SessionId(Uuid::parse_str(&input.prepared.session_id)?),
            turn_id: input.turn_id,
            tool_call_id: input.tool_call_id,
            origin: input.prepared.origin,
            operator_routing_identity: input.prepared.origin.as_str().to_owned(),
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
            expires_at: input.now + Duration::seconds(self.ttl_policy.request_ttl_seconds() as i64),
            decision_actor: None,
            decision_note: None,
            created_at: input.now,
            updated_at: input.now,
        };
        match self.authority.create_scoped_request(request).await? {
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

    pub(crate) async fn resume_registered(
        &self,
        request_id: &str,
        now: OffsetDateTime,
    ) -> Result<PreparedSandboxContinuation> {
        let mut input = self
            .pending
            .lock()
            .map_err(|_| anyhow!("approval.continuation_registry_unavailable"))?
            .remove(request_id)
            .ok_or_else(|| anyhow!("approval.continuation_orphaned"))?;
        input.now = now;
        let outcome = self.admit(input).await;
        self.pending
            .lock()
            .map_err(|_| anyhow!("approval.continuation_registry_unavailable"))?
            .remove(request_id);
        match outcome? {
            ScopedApprovalAdmission::Reusable(continuation) => Ok(continuation),
            ScopedApprovalAdmission::Waiting(_) => bail!("approval.continuation_not_approved"),
        }
    }

    pub(crate) fn discard_registered(&self, request_id: &str) -> Result<()> {
        self.pending
            .lock()
            .map_err(|_| anyhow!("approval.continuation_registry_unavailable"))?
            .remove(request_id);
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
                if record.effective_scope == Some(ApprovalScope::Once) {
                    return Ok(ScopedApprovalAdmission::Reusable(
                        PreparedSandboxContinuation {
                            plan: input.plan.clone(),
                            exec: input.exec.clone(),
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

    pub(crate) async fn latest_projection_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        Ok(self
            .authority
            .get_latest_scoped_request_for_task(task_id)
            .await?
            .as_ref()
            .map(scoped_compatibility_projection))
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
        let ingress = ingress.with_session_restriction(session_restriction);
        let origin = ingress
            .origin()
            .ok_or_else(|| anyhow!("approval.ingress.unclassified"))?;
        let actor = format!("{}:control-plane", origin.as_str());
        self.authority
            .decide_scoped_request(DecideScopedApprovalCommand {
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
    if origin != ExecutionOrigin::LocalInteractive {
        ensure!(
            input.plan.backend() == BackendKind::Docker,
            "approval.ingress.verified_docker_required"
        );
    }
    Ok(origin)
}

fn effective_reusable_candidate<'a>(
    input: &'a ScopedApprovalHandoffInput,
    origin: ExecutionOrigin,
) -> Result<(Option<&'a GrantScope>, Option<&'a GrantCoverageRequest>)> {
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
        && record.tool_call_id == input.tool_call_id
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
        approval_state: lifecycle_label(record.state).to_owned(),
        requested_action: String::new(),
        reason: record
            .reason_codes
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(","),
        resolution_note: record.decision_note.clone(),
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
    }
}

pub(crate) fn scoped_approval_required_projection(
    record: &ScopedApprovalRequestRecord,
) -> ApprovalRequiredPayload {
    let projection = scoped_compatibility_projection(record);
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
    }
}

pub(crate) const fn lifecycle_label(state: ApprovalRequestLifecycle) -> &'static str {
    match state {
        ApprovalRequestLifecycle::Pending => "PENDING",
        ApprovalRequestLifecycle::Approved => "APPROVED",
        ApprovalRequestLifecycle::Denied => "DENIED",
        ApprovalRequestLifecycle::Expired => "EXPIRED",
        ApprovalRequestLifecycle::Stale => "STALE",
        ApprovalRequestLifecycle::Orphaned => "ORPHANED",
        ApprovalRequestLifecycle::Consumed => "CONSUMED",
    }
}

#[cfg(test)]
mod tests {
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
        BrokeredOutputPreview, BrokeredOutputPreviewEntry, CapabilitySet, EnvironmentPolicy,
        ExecutionIdentity, ExecutionMode, MountAccess, MountRule, NetworkMode,
        ProcessOperationKind, ProcessPolicy, ResourceBinding, ResourceIdentity, ResourceLimits,
        RiskAssessment, SandboxControl, SandboxExecutionPlanInput, SandboxRequestIdentity,
        SecurityDigest,
    };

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

    fn plan(
        execution_id: ExecutionIdentity,
        origin: ExecutionOrigin,
        backend: BackendKind,
        normalized_fill: char,
        risks: impl IntoIterator<Item = RiskClass>,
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
                resources: ResourceLimits::bounded_defaults(),
                process: ProcessPolicy {
                    operation: ProcessOperationKind::OpaqueShell,
                    mode: ExecutionMode::OneShot,
                    allow_children: true,
                    kill_process_tree: true,
                },
                process_session_ttl_seconds: None,
                normalized_action_digest: digest(normalized_fill),
                risk: RiskAssessment::new(risks, ["approval.required"]).unwrap(),
                approval_mode: ApprovalMode::ApproveOnce,
                legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
                required_controls: controls(backend),
            })
            .unwrap(),
        )
    }

    fn input(plan: Arc<SandboxExecutionPlan>, now: OffsetDateTime) -> ScopedApprovalHandoffInput {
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
            turn_id: "turn-1".to_owned(),
            tool_call_id: "call-1".to_owned(),
            input_json: "{}".to_owned(),
            completion_mode: "tool_prompt".to_owned(),
            sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
            estimated_tool_units: 1,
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

        let acp = plan(
            ExecutionIdentity::new(),
            ExecutionOrigin::Acp,
            BackendKind::WindowsNative,
            '2',
            [RiskClass::ProcessExecute],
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
        let admission = |prepared| ScopedOutputApprovalHandoffInput {
            ingress: ingress(),
            prepared,
            turn_id: "turn-output".to_owned(),
            tool_call_id: "call-output".to_owned(),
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
}
