use std::{collections::BTreeSet, fmt, path::PathBuf, sync::Arc};

use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    ApprovalMode, ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy, BackendKind,
    BrokeredOutputApplyPlan, BrokeredOutputCandidateEvidence, EnvironmentPolicy, ExecutionIdentity,
    ExecutionOrigin, GrantCoverageRequest, GrantScope, GrantScopeInput, MountAccess, MountRule,
    NetworkMode, ResourceLimits, RiskClass, SecurityDigest,
};
use zen_agent_ports::{ApprovalAuthorityStorePort, ExecutionAuthority, WorkspaceOutputApplyPort};

use super::contracts::{
    CoordinatorError, CoordinatorErrorCode, REASON_ADMISSION_DENIED, REASON_CANCELLED,
};

pub struct BrokeredOutputApplyRequest {
    pub trusted_actor: Option<zen_agent_domain::ActorContext>,
    pub authority: ExecutionAuthority,
    pub execution_id: ExecutionIdentity,
    pub plan: BrokeredOutputApplyPlan,
    pub candidate: BrokeredOutputCandidateEvidence,
    pub reusable_coverage: Option<zen_agent_domain::GrantCoverageRequest>,
    pub expected_breaker_epoch: u64,
    pub ttl_policy: ApprovalTtlPolicy,
    pub cancellation: CancellationToken,
}

impl BrokeredOutputApplyRequest {
    pub fn validate_before_intent(&self) -> Result<(), CoordinatorError> {
        let authority_is_valid = match (&self.authority, &self.reusable_coverage) {
            (ExecutionAuthority::Once { .. }, None) => true,
            (ExecutionAuthority::Reusable { .. }, Some(coverage)) => {
                valid_reusable_coverage(self, coverage)
            }
            _ => false,
        };
        if !authority_is_valid
            || self.plan.source_execution_id() != self.candidate.source_execution_id()
            || self.plan.candidate_digest() != self.candidate.candidate_digest()
            || self.plan.candidate_evidence_digest() != self.candidate.evidence_digest()
            || self.plan.mutations().len() as u64 > self.candidate.max_entries()
            || self.plan.max_total_bytes() > self.candidate.max_total_bytes()
        {
            return Err(CoordinatorError::new(
                CoordinatorErrorCode::AdmissionDenied,
                REASON_ADMISSION_DENIED,
            ));
        }
        if self.cancellation.is_cancelled() {
            return Err(CoordinatorError::new(
                CoordinatorErrorCode::AdmissionDenied,
                REASON_CANCELLED,
            ));
        }
        Ok(())
    }

    pub(crate) async fn validate_approved_authority(
        &self,
        store: &dyn ApprovalAuthorityStorePort,
        now: OffsetDateTime,
    ) -> Result<(), CoordinatorError> {
        self.validate_before_intent()?;
        let ExecutionAuthority::Once { request_id } = &self.authority else {
            return Ok(());
        };
        let approval = store
            .get_scoped_request(request_id)
            .await
            .map_err(|_| admission_denied())?
            .ok_or_else(admission_denied)?;
        if approval.validate(&self.ttl_policy).is_err()
            || approval.request_id != *request_id
            || approval.requested_execution_id != self.execution_id
            || approval.state != ApprovalRequestLifecycle::Approved
            || approval.requested_scope != ApprovalScope::Once
            || approval.effective_scope != Some(ApprovalScope::Once)
            || approval.execution_plan_digest != *self.plan.execution_plan_digest()
            || approval.risk_classes.len() != 1
            || !approval.risk_classes.contains(&RiskClass::WorkspaceWrite)
            || approval.backend != BackendKind::BrokeredInProcess
            || approval.tool_name != "brokered.output.apply"
            || now >= approval.expires_at
        {
            return Err(admission_denied());
        }
        let binding = store
            .get_pending_output_binding(request_id)
            .await
            .map_err(|_| admission_denied())?
            .ok_or_else(admission_denied)?;
        if binding.candidate() != &self.candidate
            || binding.workspace_id() != self.plan.workspace_id()
            || binding.workspace_root().to_str() != Some(self.plan.workspace_root().display_path())
            || now >= binding.expires_at()
        {
            return Err(admission_denied());
        }
        Ok(())
    }
}

pub(crate) const BROKERED_OUTPUT_POLICY_REVISION: &str = "v0.20.0-m6-brokered-output-policy-v1";
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const BROKERED_OUTPUT_TOOL_NAME: &str = "brokered.output.apply";

#[cfg_attr(not(test), allow(dead_code))]
const OUTPUT_EXECUTION_NAMESPACE: uuid::Uuid =
    uuid::Uuid::from_u128(0x3f55a6b3_77d1_5e39_a454_00c8b2d76223);

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct BrokeredOutputApprovalContext {
    pub workspace_id: String,
    pub workspace_root: PathBuf,
    pub session_id: String,
    pub task_id: String,
    pub origin: ExecutionOrigin,
    pub ttl_policy: ApprovalTtlPolicy,
    pub expected_breaker_epoch: u64,
    pub cancellation: CancellationToken,
    pub now: OffsetDateTime,
}

#[derive(Clone)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct PreparedBrokeredOutputApproval {
    pub trusted_actor: Option<zen_agent_domain::ActorContext>,
    pub execution_id: ExecutionIdentity,
    pub candidate: BrokeredOutputCandidateEvidence,
    pub plan: BrokeredOutputApplyPlan,
    pub reusable_candidate: GrantScope,
    pub reusable_coverage: GrantCoverageRequest,
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub origin: ExecutionOrigin,
    pub ttl_policy: ApprovalTtlPolicy,
    pub expected_breaker_epoch: u64,
    pub cancellation: CancellationToken,
}

#[cfg_attr(not(test), allow(dead_code))]
impl PreparedBrokeredOutputApproval {
    pub(crate) fn into_request(
        self,
        authority: ExecutionAuthority,
        reusable: bool,
    ) -> BrokeredOutputApplyRequest {
        BrokeredOutputApplyRequest {
            trusted_actor: self.trusted_actor,
            authority,
            execution_id: self.execution_id,
            plan: self.plan,
            candidate: self.candidate,
            reusable_coverage: reusable.then_some(self.reusable_coverage),
            expected_breaker_epoch: self.expected_breaker_epoch,
            ttl_policy: self.ttl_policy,
            cancellation: self.cancellation,
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn prepare_brokered_output_approval(
    output: Arc<dyn WorkspaceOutputApplyPort>,
    candidate: BrokeredOutputCandidateEvidence,
    context: BrokeredOutputApprovalContext,
) -> Result<PreparedBrokeredOutputApproval, CoordinatorError> {
    let preview = output
        .preview(&candidate)
        .await
        .map_err(output_runtime_error)?;
    if preview.entries().is_empty()
        || preview.candidate_digest() != candidate.candidate_digest()
        || preview.candidate_evidence_digest() != candidate.evidence_digest()
    {
        return Err(admission_denied());
    }
    let plan = output
        .prepare_apply_plan(&candidate, &context.workspace_id, &context.workspace_root)
        .await
        .map_err(output_runtime_error)?;
    let execution_id = deterministic_output_execution_id(
        &candidate,
        &plan,
        &context.session_id,
        &context.task_id,
    )?;
    let max_files = u32::try_from(plan.max_files()).map_err(|_| admission_denied())?;
    let resources = ResourceLimits::bounded_defaults();
    let mounts = vec![MountRule::new(
        plan.workspace_root().clone(),
        "/workspace",
        MountAccess::ReadWrite,
        Some(plan.max_total_bytes()),
        Some(max_files),
    )
    .map_err(|_| admission_denied())?];
    let expires_at = context.now
        + time::Duration::seconds(
            context
                .ttl_policy
                .max_grant_ttl_seconds(ApprovalScope::Session)
                .ok_or_else(admission_denied)? as i64,
        );
    let reusable_candidate = GrantScope::new(
        GrantScopeInput {
            schema_revision: 1,
            policy_revision: BROKERED_OUTPUT_POLICY_REVISION.to_owned(),
            scope: ApprovalScope::Session,
            session_id: Some(context.session_id.clone()),
            workspace_id: context.workspace_id.clone(),
            allowed_tool_family: BROKERED_OUTPUT_TOOL_NAME.to_owned(),
            allowed_tool_family_digest: brokered_output_tool_descriptor_digest(),
            process_operation: None,
            process_executable: None,
            process_contract_digest: None,
            allowed_risk_classes: BTreeSet::from([RiskClass::WorkspaceWrite]),
            approval_ceiling: ApprovalMode::Approve,
            backend: BackendKind::BrokeredInProcess,
            backend_trust_revision: candidate
                .service_root_authority_digest()
                .as_str()
                .to_owned(),
            authorization_root: plan.workspace_root().clone(),
            mount_ceiling: mounts.clone(),
            network_ceiling: NetworkMode::None,
            environment_ceiling: EnvironmentPolicy::empty(),
            resource_ceiling: resources.clone(),
            brokered_writeback: true,
            normalized_action_digest: None,
            expires_at,
        },
        context.now,
        &context.ttl_policy,
    )
    .map_err(|_| admission_denied())?;
    let reusable_coverage = GrantCoverageRequest {
        presented_grant_scope_digest: reusable_candidate.grant_scope_digest().clone(),
        schema_revision: 1,
        policy_revision: BROKERED_OUTPUT_POLICY_REVISION.to_owned(),
        scope: ApprovalScope::Session,
        session_id: Some(context.session_id.clone()),
        workspace_id: context.workspace_id.clone(),
        allowed_tool_family: BROKERED_OUTPUT_TOOL_NAME.to_owned(),
        allowed_tool_family_digest: brokered_output_tool_descriptor_digest(),
        process_operation: None,
        process_executable: None,
        process_contract_digest: None,
        risk_classes: BTreeSet::from([RiskClass::WorkspaceWrite]),
        resolved_decision: ApprovalMode::Approve,
        backend: BackendKind::BrokeredInProcess,
        backend_trust_revision: candidate
            .service_root_authority_digest()
            .as_str()
            .to_owned(),
        authorization_root: plan.workspace_root().clone(),
        requested_mounts: mounts,
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        resources,
        brokered_writeback: true,
        normalized_action_digest: None,
    };
    Ok(PreparedBrokeredOutputApproval {
        trusted_actor: None,
        execution_id,
        candidate,
        plan,
        reusable_candidate,
        reusable_coverage,
        workspace_id: context.workspace_id,
        session_id: context.session_id,
        task_id: context.task_id,
        origin: context.origin,
        ttl_policy: context.ttl_policy,
        expected_breaker_epoch: context.expected_breaker_epoch,
        cancellation: context.cancellation,
    })
}

#[cfg_attr(not(test), allow(dead_code))]
fn deterministic_output_execution_id(
    candidate: &BrokeredOutputCandidateEvidence,
    plan: &BrokeredOutputApplyPlan,
    session_id: &str,
    task_id: &str,
) -> Result<ExecutionIdentity, CoordinatorError> {
    let material = format!(
        "v1\n{}\n{}\n{}\n{}",
        candidate.evidence_digest().as_str(),
        plan.execution_plan_digest().as_str(),
        session_id,
        task_id
    );
    ExecutionIdentity::parse(
        &uuid::Uuid::new_v5(&OUTPUT_EXECUTION_NAMESPACE, material.as_bytes())
            .hyphenated()
            .to_string(),
    )
    .map_err(|_| admission_denied())
}

pub(crate) fn brokered_output_tool_descriptor_digest() -> SecurityDigest {
    SecurityDigest::parse(format!(
        "sha256:{:x}",
        Sha256::digest(b"zen-agent/brokered-output-apply-descriptor/v1")
    ))
    .expect("static descriptor material produces a SHA-256 digest")
}

fn valid_reusable_coverage(
    request: &BrokeredOutputApplyRequest,
    coverage: &GrantCoverageRequest,
) -> bool {
    let expected_files = u32::try_from(request.plan.max_files()).ok();
    coverage.schema_revision == 1
        && coverage.policy_revision == BROKERED_OUTPUT_POLICY_REVISION
        && coverage.scope == ApprovalScope::Session
        && coverage
            .session_id
            .as_ref()
            .is_some_and(|value| !value.is_empty())
        && coverage.workspace_id == request.plan.workspace_id()
        && coverage.allowed_tool_family == "brokered.output.apply"
        && coverage.allowed_tool_family_digest == brokered_output_tool_descriptor_digest()
        && coverage.process_operation.is_none()
        && coverage.process_executable.is_none()
        && coverage.process_contract_digest.is_none()
        && coverage.risk_classes == BTreeSet::from([RiskClass::WorkspaceWrite])
        && coverage.resolved_decision == ApprovalMode::Approve
        && coverage.backend == BackendKind::BrokeredInProcess
        && coverage.backend_trust_revision
            == request.candidate.service_root_authority_digest().as_str()
        && coverage.authorization_root == *request.plan.workspace_root()
        && coverage.requested_mounts.len() == 1
        && coverage.requested_mounts[0].source() == request.plan.workspace_root()
        && coverage.requested_mounts[0].target() == "/workspace"
        && coverage.requested_mounts[0].access() == MountAccess::ReadWrite
        && coverage.requested_mounts[0].max_bytes() == Some(request.plan.max_total_bytes())
        && coverage.requested_mounts[0].max_files() == expected_files
        && coverage.network == NetworkMode::None
        && coverage.environment == EnvironmentPolicy::empty()
        && coverage.resources == ResourceLimits::bounded_defaults()
        && coverage.brokered_writeback
        && coverage.normalized_action_digest.is_none()
}

fn admission_denied() -> CoordinatorError {
    CoordinatorError::new(
        CoordinatorErrorCode::AdmissionDenied,
        REASON_ADMISSION_DENIED,
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn output_runtime_error(error: zen_agent_domain::SandboxRuntimeError) -> CoordinatorError {
    CoordinatorError::new(
        CoordinatorErrorCode::Runtime(error.code()),
        super::contracts::REASON_RUNTIME_FAILED,
    )
}

impl fmt::Debug for BrokeredOutputApplyRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BrokeredOutputApplyRequest")
            .field("execution_id", &self.execution_id)
            .field("execution_plan_digest", self.plan.execution_plan_digest())
            .field(
                "candidate_evidence_digest",
                self.candidate.evidence_digest(),
            )
            .field("expected_breaker_epoch", &self.expected_breaker_epoch)
            .field("cancellation_requested", &self.cancellation.is_cancelled())
            .finish()
    }
}
