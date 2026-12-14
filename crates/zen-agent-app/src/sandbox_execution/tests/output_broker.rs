use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteApprovalAuthorityStore};
use zen_agent_domain::{
    ApprovalGrantId, ApprovalMode, ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy,
    BackendGeneration, BackendKind, BrokeredOutputApplyPlan, BrokeredOutputApplyPlanInput,
    BrokeredOutputCandidateEvidence, BrokeredOutputMutation, BrokeredOutputPreview,
    BrokeredOutputPreviewEntry, BrokeredOutputStartupReconcileReport,
    BrokeredOutputStartupReconcileRequest, EnvironmentPolicy, ExecutionAuditState,
    ExecutionEffectKind, ExecutionIdentity, ExecutionOrigin, GrantCoverageRequest, GrantScope,
    GrantScopeInput, MountAccess, MountRule, NetworkMode, ResourceBinding, ResourceIdentity,
    ResourceLimits, RiskClass, SandboxArtifactIdentity, SandboxErrorCode, SandboxRuntimeError,
    ScopedApprovalRequestId, ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId,
    ToolCallId, WorkspaceOutputApplyResult, WorkspaceOutputApplyRuntimeRequest,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, BreakerMutationOutcome,
    CreateScopedApprovalOutcome, DecideScopedApprovalCommand, DecideScopedApprovalOutcome,
    ExecutionAuthority, PendingBrokeredOutputBinding, WorkspaceOutputApplyPort,
};

use crate::sandbox_execution::output_broker::{
    brokered_output_tool_descriptor_digest, prepare_brokered_output_approval,
    BROKERED_OUTPUT_POLICY_REVISION,
};
use crate::sandbox_execution::{
    BrokeredOutputApplyRequest, BrokeredOutputApprovalContext, CrashSafeExecutionCoordinator,
};

use super::support::ScriptedSandboxRuntime;
use crate::sandbox_execution::coordinator::EffectAdmissionGate;

fn digest(character: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", character.to_string().repeat(64))).unwrap()
}

pub(crate) fn fixture() -> BrokeredOutputApplyRequest {
    let source_execution_id = ExecutionIdentity::new();
    let candidate = BrokeredOutputCandidateEvidence::new(
        source_execution_id.clone(),
        digest('a'),
        SandboxArtifactIdentity::parse(format!("docker-output-v1:{source_execution_id}")).unwrap(),
        digest('b'),
        BackendGeneration::new(1).unwrap(),
        2,
        1024,
    )
    .unwrap();
    let plan = BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id,
        candidate_digest: candidate.candidate_digest().clone(),
        candidate_evidence_digest: candidate.evidence_digest().clone(),
        workspace_id: "workspace-a".to_owned(),
        workspace_root: ResourceBinding::new(
            "/workspace",
            ResourceIdentity::linux(1, 1, 1, 1, None).unwrap(),
        )
        .unwrap(),
        mutations: vec![BrokeredOutputMutation::Create {
            relative_path: "result.txt".to_owned(),
            source_digest: digest('c'),
            max_bytes: 64,
        }],
        max_files: 1,
        max_total_bytes: 1024,
    })
    .unwrap();
    BrokeredOutputApplyRequest {
        trusted_actor: None,
        authority: ExecutionAuthority::Once {
            request_id: ScopedApprovalRequestId::new(),
        },
        execution_id: ExecutionIdentity::new(),
        plan,
        candidate,
        reusable_coverage: None,
        expected_breaker_epoch: 0,
        ttl_policy: ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap(),
        cancellation: CancellationToken::new(),
    }
}

fn reusable_scope(
    request: &BrokeredOutputApplyRequest,
    session_id: &str,
    now: OffsetDateTime,
) -> (GrantScope, GrantCoverageRequest) {
    let root = request.plan.workspace_root().clone();
    let mounts = vec![MountRule::new(
        root.clone(),
        "/workspace",
        MountAccess::ReadWrite,
        Some(request.plan.max_total_bytes()),
        Some(u32::try_from(request.plan.max_files()).unwrap()),
    )
    .unwrap()];
    let resources = ResourceLimits::bounded_defaults();
    let input = GrantScopeInput {
        schema_revision: 1,
        policy_revision: BROKERED_OUTPUT_POLICY_REVISION.to_owned(),
        scope: ApprovalScope::Session,
        session_id: Some(session_id.to_owned()),
        workspace_id: request.plan.workspace_id().to_owned(),
        allowed_tool_family: "brokered.output.apply".to_owned(),
        allowed_tool_family_digest: brokered_output_tool_descriptor_digest(),
        process_operation: None,
        process_executable: None,
        process_contract_digest: None,
        allowed_risk_classes: [RiskClass::WorkspaceWrite].into_iter().collect(),
        approval_ceiling: ApprovalMode::Approve,
        backend: BackendKind::BrokeredInProcess,
        backend_trust_revision: request
            .candidate
            .service_root_authority_digest()
            .as_str()
            .to_owned(),
        authorization_root: root.clone(),
        mount_ceiling: mounts.clone(),
        network_ceiling: NetworkMode::None,
        environment_ceiling: EnvironmentPolicy::empty(),
        resource_ceiling: resources.clone(),
        brokered_writeback: true,
        normalized_action_digest: None,
        expires_at: now + time::Duration::hours(2),
    };
    let grant = GrantScope::new(input, now, &request.ttl_policy).unwrap();
    let coverage = GrantCoverageRequest {
        presented_grant_scope_digest: grant.grant_scope_digest().clone(),
        schema_revision: 1,
        policy_revision: BROKERED_OUTPUT_POLICY_REVISION.to_owned(),
        scope: ApprovalScope::Session,
        session_id: Some(session_id.to_owned()),
        workspace_id: request.plan.workspace_id().to_owned(),
        allowed_tool_family: "brokered.output.apply".to_owned(),
        allowed_tool_family_digest: brokered_output_tool_descriptor_digest(),
        process_operation: None,
        process_executable: None,
        process_contract_digest: None,
        risk_classes: [RiskClass::WorkspaceWrite].into_iter().collect(),
        resolved_decision: ApprovalMode::Approve,
        backend: BackendKind::BrokeredInProcess,
        backend_trust_revision: request
            .candidate
            .service_root_authority_digest()
            .as_str()
            .to_owned(),
        authorization_root: root,
        requested_mounts: mounts,
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        resources,
        brokered_writeback: true,
        normalized_action_digest: None,
    };
    (grant, coverage)
}

#[test]
fn output_request_accepts_once_or_matching_reusable_authority_before_intent() {
    let mut request = fixture();
    assert!(request.validate_before_intent().is_ok());

    let session_id = uuid::Uuid::new_v4().to_string();
    let (_, coverage) = reusable_scope(&request, &session_id, OffsetDateTime::now_utc());
    request.authority = ExecutionAuthority::Reusable {
        request_id: ScopedApprovalRequestId::new(),
        grant_id: ApprovalGrantId::new(),
    };
    assert!(request.validate_before_intent().is_err());
    request.reusable_coverage = Some(coverage);
    assert!(request.validate_before_intent().is_ok());
}

#[tokio::test]
async fn descriptor_gives_w1_w2_distinct_exact_plans_under_one_session_scope() {
    let first = fixture();
    let second_source = ExecutionIdentity::new();
    let second_candidate = BrokeredOutputCandidateEvidence::new(
        second_source.clone(),
        digest('d'),
        SandboxArtifactIdentity::parse(format!("docker-output-v1:{second_source}")).unwrap(),
        first.candidate.service_root_authority_digest().clone(),
        first.candidate.backend_generation(),
        first.candidate.max_entries(),
        first.candidate.max_total_bytes(),
    )
    .unwrap();
    let second_plan = BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id: second_source,
        candidate_digest: second_candidate.candidate_digest().clone(),
        candidate_evidence_digest: second_candidate.evidence_digest().clone(),
        workspace_id: first.plan.workspace_id().to_owned(),
        workspace_root: first.plan.workspace_root().clone(),
        mutations: vec![BrokeredOutputMutation::Replace {
            relative_path: "result.txt".to_owned(),
            source_digest: digest('e'),
            expected_target: ResourceBinding::new(
                "/workspace/result.txt",
                ResourceIdentity::linux(1, 1, 1, 2, Some(digest('f'))).unwrap(),
            )
            .unwrap(),
            expected_target_digest: digest('f'),
            max_bytes: 64,
        }],
        max_files: first.plan.max_files(),
        max_total_bytes: first.plan.max_total_bytes(),
    })
    .unwrap();
    let first_preview = BrokeredOutputPreview::new(
        &first.candidate,
        vec![BrokeredOutputPreviewEntry::new("result.txt".to_owned(), digest('c'), 64).unwrap()],
    )
    .unwrap();
    let second_preview = BrokeredOutputPreview::new(
        &second_candidate,
        vec![BrokeredOutputPreviewEntry::new("result.txt".to_owned(), digest('e'), 64).unwrap()],
    )
    .unwrap();
    let broker = ScriptedOutputBroker::new(Vec::new())
        .with_previews(vec![Ok(first_preview), Ok(second_preview)])
        .with_plans(vec![Ok(first.plan.clone()), Ok(second_plan)]);
    let now = OffsetDateTime::now_utc();
    let context = |now| BrokeredOutputApprovalContext {
        workspace_id: "workspace-a".to_owned(),
        workspace_root: std::path::PathBuf::from("/workspace"),
        session_id: "550e8400-e29b-41d4-a716-446655440002".to_owned(),
        task_id: "550e8400-e29b-41d4-a716-446655440003".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        ttl_policy: ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap(),
        expected_breaker_epoch: 0,
        cancellation: CancellationToken::new(),
        now,
    };

    let w1 = prepare_brokered_output_approval(broker.clone(), first.candidate, context(now))
        .await
        .unwrap();
    let w2 = prepare_brokered_output_approval(broker, second_candidate, context(now))
        .await
        .unwrap();

    assert_ne!(w1.execution_id, w2.execution_id);
    assert_ne!(
        w1.plan.execution_plan_digest(),
        w2.plan.execution_plan_digest()
    );
    assert_eq!(
        w1.reusable_candidate.grant_scope_digest(),
        w2.reusable_candidate.grant_scope_digest()
    );
    assert_eq!(
        w1.reusable_candidate
            .covers(&w2.reusable_coverage, now, false),
        zen_agent_domain::GrantCoverage::Covered
    );
}

#[test]
fn output_request_rejects_candidate_substitution_before_intent() {
    let mut request = fixture();
    request.candidate = BrokeredOutputCandidateEvidence::new(
        request.candidate.source_execution_id().clone(),
        digest('d'),
        request.candidate.opaque_locator().clone(),
        request.candidate.service_root_authority_digest().clone(),
        request.candidate.backend_generation(),
        request.candidate.max_entries(),
        request.candidate.max_total_bytes(),
    )
    .unwrap();
    assert!(request.validate_before_intent().is_err());
}

async fn approved_store(
    request: &BrokeredOutputApplyRequest,
    risk: RiskClass,
    backend: BackendKind,
) -> (tempfile::TempDir, Arc<SqliteApprovalAuthorityStore>) {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("m5-output-approval.db");
    migrate_approval_authority_v0200(&database).await.unwrap();
    let store = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&database, request.ttl_policy.clone())
            .await
            .unwrap(),
    );
    assert!(matches!(
        store
            .verify_startup_audit_health(0, OffsetDateTime::now_utc())
            .await
            .unwrap(),
        BreakerMutationOutcome::AlreadyApplied(_)
    ));
    let ExecutionAuthority::Once { request_id } = &request.authority else {
        panic!("fixture uses once authority");
    };
    let now = OffsetDateTime::now_utc();
    let approval = ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: request_id.clone(),
        requested_execution_id: request.execution_id.clone(),
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        turn_id: format!("turn-{}", uuid::Uuid::new_v4()),
        tool_call_id: format!("call-{}", uuid::Uuid::new_v4()),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: "brokered.output.apply".to_owned(),
        tool_descriptor_digest: digest('e'),
        risk_classes: [RiskClass::WorkspaceWrite].into_iter().collect(),
        reason_codes: ["approval.required".to_owned()].into_iter().collect(),
        summary: zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
            "brokered.output.apply",
            request.plan.execution_plan_digest(),
            None,
        )
        .unwrap(),
        backend: BackendKind::BrokeredInProcess,
        execution_plan_digest: request.plan.execution_plan_digest().clone(),
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: [ApprovalScope::Once].into_iter().collect(),
        effective_scope: None,
        policy_revision: "policy-v1".to_owned(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at: now + time::Duration::minutes(10),
        decision_actor: None,
        decision_note: None,
        created_at: now,
        updated_at: now,
    };
    let binding = PendingBrokeredOutputBinding::new(
        request_id.clone(),
        request.candidate.clone(),
        request.plan.workspace_id().to_owned(),
        request.plan.workspace_root().display_path().into(),
        approval.session_id.clone(),
        approval.task_id.clone(),
        ToolCallId(uuid::Uuid::new_v4()),
        None,
        "tool_prompt".to_owned(),
        approval.expires_at,
    )
    .unwrap();
    assert!(matches!(
        store
            .create_scoped_output_request(approval.clone(), binding)
            .await
            .unwrap(),
        CreateScopedApprovalOutcome::Created(_)
    ));
    if risk != RiskClass::WorkspaceWrite || backend != BackendKind::BrokeredInProcess {
        let connection = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(database.join("runtime-v0200.sqlite3")),
        )
        .await
        .unwrap();
        sqlx::query("UPDATE scoped_approval_requests_v1 SET risk_classes_json=?, backend_kind=? WHERE request_id=?")
            .bind(serde_json::to_string(&[risk]).unwrap())
            .bind(if backend == BackendKind::Docker { "DOCKER" } else { "BROKERED_IN_PROCESS" })
            .bind(request_id.to_string())
            .execute(&connection)
            .await
            .unwrap();
    }
    assert!(matches!(
        store
            .decide_scoped_request(DecideScopedApprovalCommand {
                trust_binding: None,
                trusted_actor: None,
                request_id: request_id.clone(),
                expected_updated_at: approval.updated_at,
                decision: ApprovalDecision::Approve,
                selected_scope: approval.requested_scope,
                actor: "operator-a".to_owned(),
                note: "approve once".to_owned(),
                ttl_policy: request.ttl_policy.clone(),
                now: now + time::Duration::seconds(1),
            })
            .await
            .unwrap(),
        DecideScopedApprovalOutcome::Resolved(_)
    ));
    (directory, store)
}

#[tokio::test]
async fn output_preflight_requires_matching_real_m3_workspace_write_approval() {
    let request = fixture();
    let (_directory, store) = approved_store(
        &request,
        RiskClass::WorkspaceWrite,
        BackendKind::BrokeredInProcess,
    )
    .await;
    let now = OffsetDateTime::now_utc();

    assert!(request
        .validate_approved_authority(store.as_ref(), now)
        .await
        .is_ok());
    assert!(store.list_recovery_candidates(1).await.unwrap().is_empty());
}

#[tokio::test]
async fn output_preflight_rejects_approved_request_without_candidate_binding() {
    let request = fixture();
    let (directory, store) = approved_store(
        &request,
        RiskClass::WorkspaceWrite,
        BackendKind::BrokeredInProcess,
    )
    .await;
    let database = directory
        .path()
        .join("m5-output-approval.db")
        .join("runtime-v0200.sqlite3");
    let connection = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(database),
    )
    .await
    .unwrap();
    sqlx::query("DELETE FROM pending_output_bindings_v1")
        .execute(&connection)
        .await
        .unwrap();
    assert!(request
        .validate_approved_authority(store.as_ref(), OffsetDateTime::now_utc())
        .await
        .is_err());
}

#[tokio::test]
async fn process_risk_approval_cannot_be_substituted_for_output_apply() {
    let request = fixture();
    let (_directory, store) =
        approved_store(&request, RiskClass::ProcessExecute, BackendKind::Docker).await;

    assert!(request
        .validate_approved_authority(store.as_ref(), OffsetDateTime::now_utc())
        .await
        .is_err());
    assert!(store.list_recovery_candidates(1).await.unwrap().is_empty());
}

#[tokio::test]
async fn approved_output_execution_and_plan_cannot_be_substituted() {
    let mut changed_execution = fixture();
    let (_directory, store) = approved_store(
        &changed_execution,
        RiskClass::WorkspaceWrite,
        BackendKind::BrokeredInProcess,
    )
    .await;
    changed_execution.execution_id = ExecutionIdentity::new();
    assert!(changed_execution
        .validate_approved_authority(store.as_ref(), OffsetDateTime::now_utc())
        .await
        .is_err());
    assert!(store.list_recovery_candidates(1).await.unwrap().is_empty());

    let mut changed_plan = fixture();
    let (_directory, store) = approved_store(
        &changed_plan,
        RiskClass::WorkspaceWrite,
        BackendKind::BrokeredInProcess,
    )
    .await;
    changed_plan.plan = BrokeredOutputApplyPlan::new(BrokeredOutputApplyPlanInput {
        source_execution_id: changed_plan.candidate.source_execution_id().clone(),
        candidate_digest: changed_plan.candidate.candidate_digest().clone(),
        candidate_evidence_digest: changed_plan.candidate.evidence_digest().clone(),
        workspace_id: "workspace-a".to_owned(),
        workspace_root: ResourceBinding::new(
            "/workspace",
            ResourceIdentity::linux(1, 1, 1, 1, None).unwrap(),
        )
        .unwrap(),
        mutations: vec![BrokeredOutputMutation::Create {
            relative_path: "different.txt".to_owned(),
            source_digest: digest('c'),
            max_bytes: 64,
        }],
        max_files: 1,
        max_total_bytes: 1024,
    })
    .unwrap();
    assert!(changed_plan
        .validate_approved_authority(store.as_ref(), OffsetDateTime::now_utc())
        .await
        .is_err());
    assert!(store.list_recovery_candidates(1).await.unwrap().is_empty());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputCall {
    Apply,
    Discard,
    Reconcile,
}

pub(crate) struct ScriptedOutputBroker {
    calls: Mutex<Vec<OutputCall>>,
    reconciled_pending_sources: Mutex<Vec<Vec<String>>>,
    previews: Mutex<VecDeque<Result<BrokeredOutputPreview, SandboxRuntimeError>>>,
    plans: Mutex<VecDeque<Result<BrokeredOutputApplyPlan, SandboxRuntimeError>>>,
    apply: Mutex<VecDeque<Result<WorkspaceOutputApplyResult, SandboxRuntimeError>>>,
    reconcile: Mutex<VecDeque<Result<BrokeredOutputStartupReconcileReport, SandboxRuntimeError>>>,
}

impl ScriptedOutputBroker {
    pub(crate) fn new(
        apply: Vec<Result<WorkspaceOutputApplyResult, SandboxRuntimeError>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            reconciled_pending_sources: Mutex::new(Vec::new()),
            previews: Mutex::new(VecDeque::new()),
            plans: Mutex::new(VecDeque::new()),
            apply: Mutex::new(apply.into()),
            reconcile: Mutex::new(VecDeque::new()),
        })
    }

    pub(crate) fn with_previews(
        mut self: Arc<Self>,
        previews: Vec<Result<BrokeredOutputPreview, SandboxRuntimeError>>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().previews = Mutex::new(previews.into());
        self
    }

    pub(crate) fn with_plans(
        mut self: Arc<Self>,
        plans: Vec<Result<BrokeredOutputApplyPlan, SandboxRuntimeError>>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().plans = Mutex::new(plans.into());
        self
    }

    pub(crate) fn with_reconcile(
        mut self: Arc<Self>,
        reconcile: Vec<Result<BrokeredOutputStartupReconcileReport, SandboxRuntimeError>>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().reconcile = Mutex::new(reconcile.into());
        self
    }

    pub(crate) fn calls(&self) -> Vec<OutputCall> {
        self.calls.lock().unwrap().clone()
    }

    pub(crate) fn reconciled_pending_sources(&self) -> Vec<Vec<String>> {
        self.reconciled_pending_sources.lock().unwrap().clone()
    }
}

#[async_trait]
impl WorkspaceOutputApplyPort for ScriptedOutputBroker {
    async fn preview(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
    ) -> Result<BrokeredOutputPreview, SandboxRuntimeError> {
        self.previews
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(BrokeredOutputPreview::from_candidate(candidate)))
    }

    async fn prepare_apply_plan(
        &self,
        _: &BrokeredOutputCandidateEvidence,
        _: &str,
        _: &std::path::Path,
    ) -> Result<BrokeredOutputApplyPlan, SandboxRuntimeError> {
        self.plans.lock().unwrap().pop_front().unwrap_or_else(|| {
            Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ))
        })
    }

    async fn apply_once(
        &self,
        _: WorkspaceOutputApplyRuntimeRequest,
    ) -> Result<WorkspaceOutputApplyResult, SandboxRuntimeError> {
        self.calls.lock().unwrap().push(OutputCall::Apply);
        self.apply.lock().unwrap().pop_front().unwrap_or_else(|| {
            Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ))
        })
    }

    async fn discard(
        &self,
        _: &BrokeredOutputCandidateEvidence,
    ) -> Result<(), SandboxRuntimeError> {
        self.calls.lock().unwrap().push(OutputCall::Discard);
        Ok(())
    }

    async fn reconcile_startup(
        &self,
        request: BrokeredOutputStartupReconcileRequest,
    ) -> Result<BrokeredOutputStartupReconcileReport, SandboxRuntimeError> {
        self.calls.lock().unwrap().push(OutputCall::Reconcile);
        self.reconciled_pending_sources.lock().unwrap().push(
            request
                .pending_approvals()
                .iter()
                .map(|candidate| candidate.source_execution_id().to_string())
                .collect(),
        );
        self.reconcile
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| {
                BrokeredOutputStartupReconcileReport::new(0, 0, 0, 0).map_err(|_| {
                    SandboxRuntimeError::from_code(SandboxErrorCode::ResourceIdentityChanged)
                })
            })
    }
}

fn coordinator(
    store: Arc<SqliteApprovalAuthorityStore>,
    output: Arc<ScriptedOutputBroker>,
) -> CrashSafeExecutionCoordinator {
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    CrashSafeExecutionCoordinator::new(
        store,
        ScriptedSandboxRuntime::new(vec![], vec![], vec![], vec![]),
        gate,
    )
    .with_output_broker(output)
}

#[tokio::test]
pub(super) async fn output_apply_records_independent_once_lifecycle_and_calls_broker_once() {
    let request = fixture();
    let execution_id = request.execution_id.clone();
    let (_directory, store) = approved_store(
        &request,
        RiskClass::WorkspaceWrite,
        BackendKind::BrokeredInProcess,
    )
    .await;
    let output = ScriptedOutputBroker::new(vec![Ok(WorkspaceOutputApplyResult::new(vec![
        "result.txt".to_owned(),
    ])
    .unwrap())]);

    let result = coordinator(store.clone(), output.clone())
        .apply_brokered_output(request)
        .await
        .unwrap();

    assert_eq!(output.calls(), [OutputCall::Apply]);
    assert_eq!(result.execution.state, ExecutionAuditState::Succeeded);
    assert_eq!(
        result.execution.effect_kind,
        ExecutionEffectKind::BrokeredOutputApply
    );
    let persisted = store
        .get_execution_intent(&execution_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted.state, ExecutionAuditState::Succeeded);
    assert_eq!(
        persisted.effect_kind,
        ExecutionEffectKind::BrokeredOutputApply
    );
}

#[tokio::test]
async fn output_conflict_is_failed_without_retry_and_candidate_is_discarded() {
    let request = fixture();
    let execution_id = request.execution_id.clone();
    let (_directory, store) = approved_store(
        &request,
        RiskClass::WorkspaceWrite,
        BackendKind::BrokeredInProcess,
    )
    .await;
    let output = ScriptedOutputBroker::new(vec![Err(SandboxRuntimeError::from_code(
        SandboxErrorCode::OutputApplyConflict,
    ))]);

    let error = coordinator(store.clone(), output.clone())
        .apply_brokered_output(request)
        .await
        .unwrap_err();

    assert_eq!(
        error.code(),
        crate::sandbox_execution::CoordinatorErrorCode::Runtime(
            SandboxErrorCode::OutputApplyConflict
        )
    );
    assert_eq!(output.calls(), [OutputCall::Apply, OutputCall::Discard]);
    assert_eq!(
        store
            .get_execution_intent(&execution_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        ExecutionAuditState::Failed
    );
}

#[tokio::test]
async fn output_ambiguity_is_never_retried_and_opens_breaker() {
    let request = fixture();
    let execution_id = request.execution_id.clone();
    let (_directory, store) = approved_store(
        &request,
        RiskClass::WorkspaceWrite,
        BackendKind::BrokeredInProcess,
    )
    .await;
    let output = ScriptedOutputBroker::new(vec![Err(SandboxRuntimeError::from_code(
        SandboxErrorCode::OutputApplyAmbiguous,
    ))]);

    assert!(coordinator(store.clone(), output.clone())
        .apply_brokered_output(request)
        .await
        .is_err());

    assert_eq!(output.calls(), [OutputCall::Apply]);
    assert_eq!(
        store
            .get_execution_intent(&execution_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        ExecutionAuditState::StartAmbiguous
    );
    assert_eq!(
        store.load_effect_admission().await.unwrap().health,
        zen_agent_domain::AuditBreakerHealth::Open
    );
}

#[tokio::test]
async fn mismatched_applied_paths_are_ambiguous_and_open_breaker() {
    let request = fixture();
    let execution_id = request.execution_id.clone();
    let (_directory, store) = approved_store(
        &request,
        RiskClass::WorkspaceWrite,
        BackendKind::BrokeredInProcess,
    )
    .await;
    let output = ScriptedOutputBroker::new(vec![Ok(WorkspaceOutputApplyResult::new(vec![
        "other.txt".to_owned(),
    ])
    .unwrap())]);

    assert!(coordinator(store.clone(), output.clone())
        .apply_brokered_output(request)
        .await
        .is_err());

    assert_eq!(output.calls(), [OutputCall::Apply]);
    assert_eq!(
        store
            .get_execution_intent(&execution_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        ExecutionAuditState::StartAmbiguous
    );
    assert_eq!(
        store.load_effect_admission().await.unwrap().health,
        zen_agent_domain::AuditBreakerHealth::Open
    );
}

#[tokio::test]
async fn stale_breaker_epoch_rejects_output_before_intent_or_broker_call() {
    let mut request = fixture();
    let (_directory, store) = approved_store(
        &request,
        RiskClass::WorkspaceWrite,
        BackendKind::BrokeredInProcess,
    )
    .await;
    request.expected_breaker_epoch = 1;
    let output = ScriptedOutputBroker::new(Vec::new());

    let error = coordinator(store.clone(), output.clone())
        .apply_brokered_output(request)
        .await
        .unwrap_err();

    assert_eq!(
        error.code(),
        crate::sandbox_execution::CoordinatorErrorCode::AdmissionDenied
    );
    assert!(output.calls().is_empty());
    assert!(store.list_recovery_candidates(1).await.unwrap().is_empty());
}
