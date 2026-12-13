use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, ApprovalTtlPolicy, AuditBreakerHealth, BackendGeneration,
    BackendHealth, BackendKind, BoundedStdioExchange, BoundedStdioReply, CapabilitySet,
    EnvironmentPolicy, ExecutionAuditState, ExecutionIdentity, ExecutionOrigin, LeaseNonce,
    LeaseOwnerToken, MountAccess, MountRule, PreparedResourceBinding, PreparedSandboxEvidence,
    ProcessOperationKind, ProcessPolicy, ProcessSessionHandle, ReconcileOutcome, ReconcileRequest,
    ResourceBinding, ResourceIdentity, ResourceLimits, RiskAssessment, RiskClass,
    SandboxArtifactIdentity, SandboxAttestation, SandboxControl, SandboxErrorCode,
    SandboxExecRequest, SandboxExecResult, SandboxExecutionPlan, SandboxExecutionPlanInput,
    SandboxLease, SandboxLeaseId, SandboxPrepareRequest, SandboxProbeRequest,
    SandboxRequestIdentity, SandboxRuntimeError, SandboxStartupReconcileReport,
    SandboxStartupReconcileRequest, SandboxTermination, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SecurityDigest,
};
use zen_agent_ports::{
    AdvanceExecutionCommand, AdvanceExecutionOutcome, ApprovalAuthorityStorePort,
    BeginExecutionIntentCommand, BeginExecutionIntentOutcome, BreakerMutationOutcome,
    CreateScopedApprovalOutcome, DecideScopedApprovalCommand, DecideScopedApprovalOutcome,
    EffectAdmissionOutcome, EffectAdmissionSnapshot, GrantRevocationOutcome,
    OpenAuditBreakerCommand, PendingBrokeredOutputBinding, RepairAuditBreakerCommand,
    ReusableGrantOutcome, ReusableGrantQuery, RevokeGrantCommand, SandboxRuntimePort,
    TransitionScopedRequestCommand, TransitionScopedRequestOutcome,
};

use super::super::CoordinateExecutionRequest;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StoreCall {
    LoadAdmission,
    VerifyStartup,
    ListRecovery(usize),
    ListLiveOutput(usize),
    GetExecution,
    Admission,
    Begin,
    Advance(ExecutionAuditState),
    OpenBreaker,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RuntimeCall {
    Prepare,
    Activate,
    CollectOutput,
    Exchange,
    Terminate,
    Reconcile,
    ReconcileStartup,
}

pub(crate) enum Script<T> {
    Value(T),
    Fail(&'static str),
}

pub(crate) struct RecordingApprovalAuthorityStore {
    calls: Mutex<Vec<StoreCall>>,
    advance_commands: Mutex<Vec<AdvanceExecutionCommand>>,
    breaker_commands: Mutex<Vec<OpenAuditBreakerCommand>>,
    admissions: Mutex<VecDeque<Script<EffectAdmissionOutcome>>>,
    begins: Mutex<VecDeque<Script<BeginExecutionIntentOutcome>>>,
    advances: Mutex<VecDeque<Script<AdvanceExecutionOutcome>>>,
    breaker: Mutex<VecDeque<Script<BreakerMutationOutcome>>>,
    loaded_admission: Mutex<VecDeque<Script<EffectAdmissionSnapshot>>>,
    startup_health: Mutex<VecDeque<Script<BreakerMutationOutcome>>>,
    recovery_pages: Mutex<VecDeque<Script<Vec<zen_agent_domain::ExecutionIntentRecord>>>>,
    live_output_bindings: Mutex<Vec<PendingBrokeredOutputBinding>>,
    executions: Mutex<VecDeque<Script<Option<zen_agent_domain::ExecutionIntentRecord>>>>,
    scoped_requests: Mutex<VecDeque<Script<Option<ScopedApprovalRequestRecord>>>>,
}

impl RecordingApprovalAuthorityStore {
    pub(crate) fn new(
        admissions: Vec<Script<EffectAdmissionOutcome>>,
        begins: Vec<Script<BeginExecutionIntentOutcome>>,
        advances: Vec<Script<AdvanceExecutionOutcome>>,
        breaker: Vec<Script<BreakerMutationOutcome>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            advance_commands: Mutex::new(Vec::new()),
            breaker_commands: Mutex::new(Vec::new()),
            admissions: Mutex::new(admissions.into()),
            begins: Mutex::new(begins.into()),
            advances: Mutex::new(advances.into()),
            breaker: Mutex::new(breaker.into()),
            loaded_admission: Mutex::new(VecDeque::new()),
            startup_health: Mutex::new(VecDeque::new()),
            recovery_pages: Mutex::new(VecDeque::new()),
            live_output_bindings: Mutex::new(Vec::new()),
            executions: Mutex::new(VecDeque::new()),
            scoped_requests: Mutex::new(VecDeque::new()),
        })
    }

    pub(crate) fn with_startup_recovery(
        mut self: Arc<Self>,
        loaded_admission: Vec<Script<EffectAdmissionSnapshot>>,
        startup_health: Vec<Script<BreakerMutationOutcome>>,
        recovery_pages: Vec<Script<Vec<zen_agent_domain::ExecutionIntentRecord>>>,
        executions: Vec<Script<Option<zen_agent_domain::ExecutionIntentRecord>>>,
    ) -> Arc<Self> {
        let store = Arc::get_mut(&mut self).unwrap();
        store.loaded_admission = Mutex::new(loaded_admission.into());
        store.startup_health = Mutex::new(startup_health.into());
        store.recovery_pages = Mutex::new(recovery_pages.into());
        store.executions = Mutex::new(executions.into());
        self
    }

    pub(crate) fn calls(&self) -> Vec<StoreCall> {
        self.calls.lock().unwrap().clone()
    }
    pub(crate) fn with_scoped_request(
        mut self: Arc<Self>,
        record: Option<ScopedApprovalRequestRecord>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().scoped_requests =
            Mutex::new(vec![Script::Value(record)].into());
        self
    }

    pub(crate) fn with_live_output_bindings(
        mut self: Arc<Self>,
        bindings: Vec<PendingBrokeredOutputBinding>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().live_output_bindings = Mutex::new(bindings);
        self
    }

    pub(crate) fn advance_commands(&self) -> Vec<AdvanceExecutionCommand> {
        self.advance_commands.lock().unwrap().clone()
    }

    pub(crate) fn breaker_commands(&self) -> Vec<OpenAuditBreakerCommand> {
        self.breaker_commands.lock().unwrap().clone()
    }
}

fn pop<T>(queue: &Mutex<VecDeque<Script<T>>>, boundary: &'static str) -> Result<T> {
    match queue.lock().unwrap().pop_front() {
        Some(Script::Value(value)) => Ok(value),
        Some(Script::Fail(message)) => Err(anyhow!(message)),
        None => Err(anyhow!("unexpected {boundary} call")),
    }
}

#[async_trait]
impl ApprovalAuthorityStorePort for RecordingApprovalAuthorityStore {
    async fn create_scoped_request(
        &self,
        _: ScopedApprovalRequestRecord,
    ) -> Result<CreateScopedApprovalOutcome> {
        Err(anyhow!("unexpected create_scoped_request call"))
    }
    async fn create_scoped_output_request(
        &self,
        _: ScopedApprovalRequestRecord,
        _: PendingBrokeredOutputBinding,
    ) -> Result<CreateScopedApprovalOutcome> {
        Err(anyhow!("unexpected create_scoped_output_request call"))
    }
    async fn get_pending_output_binding(
        &self,
        _: &ScopedApprovalRequestId,
    ) -> Result<Option<PendingBrokeredOutputBinding>> {
        Err(anyhow!("unexpected get_pending_output_binding call"))
    }
    async fn list_live_output_bindings(
        &self,
        limit: usize,
        _: OffsetDateTime,
    ) -> Result<Vec<PendingBrokeredOutputBinding>> {
        self.calls
            .lock()
            .unwrap()
            .push(StoreCall::ListLiveOutput(limit));
        Ok(self.live_output_bindings.lock().unwrap().clone())
    }
    async fn list_expired_pending_output_requests(
        &self,
        _: usize,
        _: OffsetDateTime,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        Err(anyhow!(
            "unexpected list_expired_pending_output_requests call"
        ))
    }
    async fn retire_expired_output_binding(&self, _: &ScopedApprovalRequestId) -> Result<bool> {
        Err(anyhow!("unexpected retire_expired_output_binding call"))
    }
    async fn get_scoped_request(
        &self,
        _: &ScopedApprovalRequestId,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        pop(&self.scoped_requests, "get_scoped_request")
    }
    async fn decide_scoped_request(
        &self,
        _: DecideScopedApprovalCommand,
    ) -> Result<DecideScopedApprovalOutcome> {
        Err(anyhow!("unexpected decide_scoped_request call"))
    }
    async fn transition_scoped_request(
        &self,
        _: TransitionScopedRequestCommand,
    ) -> Result<TransitionScopedRequestOutcome> {
        Err(anyhow!("unexpected transition_scoped_request call"))
    }
    async fn find_reusable_grant(&self, _: ReusableGrantQuery) -> Result<ReusableGrantOutcome> {
        Err(anyhow!("unexpected find_reusable_grant call"))
    }
    async fn revoke_grant(&self, _: RevokeGrantCommand) -> Result<GrantRevocationOutcome> {
        Err(anyhow!("unexpected revoke_grant call"))
    }
    async fn begin_execution_intent(
        &self,
        _: BeginExecutionIntentCommand,
    ) -> Result<BeginExecutionIntentOutcome> {
        self.calls.lock().unwrap().push(StoreCall::Begin);
        pop(&self.begins, "begin_execution_intent")
    }
    async fn get_execution_intent(
        &self,
        _: &ExecutionIdentity,
    ) -> Result<Option<zen_agent_domain::ExecutionIntentRecord>> {
        self.calls.lock().unwrap().push(StoreCall::GetExecution);
        pop(&self.executions, "get_execution_intent")
    }
    async fn advance_execution(
        &self,
        command: AdvanceExecutionCommand,
    ) -> Result<AdvanceExecutionOutcome> {
        self.calls
            .lock()
            .unwrap()
            .push(StoreCall::Advance(command.next_state));
        self.advance_commands.lock().unwrap().push(command);
        pop(&self.advances, "advance_execution")
    }
    async fn list_recovery_candidates(
        &self,
        limit: usize,
    ) -> Result<Vec<zen_agent_domain::ExecutionIntentRecord>> {
        self.calls
            .lock()
            .unwrap()
            .push(StoreCall::ListRecovery(limit));
        pop(&self.recovery_pages, "list_recovery_candidates")
    }
    async fn load_effect_admission(&self) -> Result<EffectAdmissionSnapshot> {
        self.calls.lock().unwrap().push(StoreCall::LoadAdmission);
        pop(&self.loaded_admission, "load_effect_admission")
    }
    async fn verify_startup_audit_health(
        &self,
        _: u64,
        _: OffsetDateTime,
    ) -> Result<BreakerMutationOutcome> {
        self.calls.lock().unwrap().push(StoreCall::VerifyStartup);
        pop(&self.startup_health, "verify_startup_audit_health")
    }
    async fn check_effect_admission(
        &self,
        _: u64,
        _: OffsetDateTime,
    ) -> Result<EffectAdmissionOutcome> {
        self.calls.lock().unwrap().push(StoreCall::Admission);
        pop(&self.admissions, "check_effect_admission")
    }
    async fn open_audit_breaker(
        &self,
        command: OpenAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome> {
        self.calls.lock().unwrap().push(StoreCall::OpenBreaker);
        self.breaker_commands.lock().unwrap().push(command);
        pop(&self.breaker, "open_audit_breaker")
    }
    async fn repair_audit_breaker(
        &self,
        _: RepairAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome> {
        Err(anyhow!("unexpected repair_audit_breaker call"))
    }
}

pub(crate) struct ScriptedSandboxRuntime {
    calls: Mutex<Vec<RuntimeCall>>,
    prepare: Mutex<VecDeque<Result<SandboxLease, SandboxRuntimeError>>>,
    activate: Mutex<VecDeque<Result<SandboxExecResult, SandboxRuntimeError>>>,
    output_candidates: Mutex<
        VecDeque<
            Result<Option<zen_agent_domain::BrokeredOutputCandidateEvidence>, SandboxRuntimeError>,
        >,
    >,
    terminate: Mutex<VecDeque<Result<SandboxTermination, SandboxRuntimeError>>>,
    reconcile: Mutex<VecDeque<Result<ReconcileOutcome, SandboxRuntimeError>>>,
    exchanges: Mutex<VecDeque<Result<BoundedStdioReply, SandboxRuntimeError>>>,
    exchange_payloads: Mutex<Vec<Vec<u8>>>,
    startup_reconcile: Mutex<VecDeque<Result<SandboxStartupReconcileReport, SandboxRuntimeError>>>,
    startup_requests: Mutex<Vec<SandboxStartupReconcileRequest>>,
    allow_process_session: bool,
    health: BackendHealth,
    pub(crate) prepare_started: Notify,
    pub(crate) release_prepare: Notify,
    pub(crate) block_prepare: bool,
    pub(crate) activate_started: Notify,
    pub(crate) release_activate: Notify,
    pub(crate) block_activate: bool,
}

impl ScriptedSandboxRuntime {
    pub(crate) fn new(
        prepare: Vec<Result<SandboxLease, SandboxRuntimeError>>,
        activate: Vec<Result<SandboxExecResult, SandboxRuntimeError>>,
        terminate: Vec<Result<SandboxTermination, SandboxRuntimeError>>,
        reconcile: Vec<Result<ReconcileOutcome, SandboxRuntimeError>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            prepare: Mutex::new(prepare.into()),
            activate: Mutex::new(activate.into()),
            output_candidates: Mutex::new(VecDeque::new()),
            terminate: Mutex::new(terminate.into()),
            reconcile: Mutex::new(reconcile.into()),
            exchanges: Mutex::new(VecDeque::new()),
            exchange_payloads: Mutex::new(Vec::new()),
            startup_reconcile: Mutex::new(VecDeque::new()),
            startup_requests: Mutex::new(Vec::new()),
            allow_process_session: false,
            health: BackendHealth::Unavailable(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            )),
            prepare_started: Notify::new(),
            release_prepare: Notify::new(),
            block_prepare: false,
            activate_started: Notify::new(),
            release_activate: Notify::new(),
            block_activate: false,
        })
    }

    pub(crate) fn calls(&self) -> Vec<RuntimeCall> {
        self.calls.lock().unwrap().clone()
    }
    pub(crate) fn with_health(mut self: Arc<Self>, health: BackendHealth) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().health = health;
        self
    }
    pub(crate) fn exchange_payloads(&self) -> Vec<Vec<u8>> {
        self.exchange_payloads.lock().unwrap().clone()
    }

    pub(crate) fn startup_requests(&self) -> Vec<SandboxStartupReconcileRequest> {
        self.startup_requests.lock().unwrap().clone()
    }

    pub(crate) fn with_blocked_prepare(mut self: Arc<Self>) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().block_prepare = true;
        self
    }

    pub(crate) fn with_blocked_activation(mut self: Arc<Self>) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().block_activate = true;
        self
    }

    pub(crate) fn with_process_session(
        mut self: Arc<Self>,
        exchanges: Vec<Result<BoundedStdioReply, SandboxRuntimeError>>,
    ) -> Arc<Self> {
        let runtime = Arc::get_mut(&mut self).unwrap();
        runtime.allow_process_session = true;
        runtime.exchanges = Mutex::new(exchanges.into());
        self
    }

    pub(crate) fn with_output_candidates(
        mut self: Arc<Self>,
        candidates: Vec<
            Result<Option<zen_agent_domain::BrokeredOutputCandidateEvidence>, SandboxRuntimeError>,
        >,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().output_candidates = Mutex::new(candidates.into());
        self
    }

    pub(crate) fn with_startup_reconcile(
        mut self: Arc<Self>,
        reports: Vec<Result<SandboxStartupReconcileReport, SandboxRuntimeError>>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().startup_reconcile = Mutex::new(reports.into());
        self
    }
}

fn runtime_pop<T>(
    queue: &Mutex<VecDeque<Result<T, SandboxRuntimeError>>>,
) -> Result<T, SandboxRuntimeError> {
    queue.lock().unwrap().pop_front().unwrap_or_else(|| {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    })
}

#[async_trait]
impl SandboxRuntimePort for ScriptedSandboxRuntime {
    async fn probe(
        &self,
        _: SandboxProbeRequest,
    ) -> Result<SandboxAttestation, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }
    async fn prepare(
        &self,
        _: SandboxExecutionPlan,
        _: SandboxPrepareRequest,
    ) -> Result<SandboxLease, SandboxRuntimeError> {
        self.calls.lock().unwrap().push(RuntimeCall::Prepare);
        self.prepare_started.notify_one();
        if self.block_prepare {
            self.release_prepare.notified().await;
        }
        runtime_pop(&self.prepare)
    }
    async fn activate_one_shot(
        &self,
        lease: &mut SandboxLease,
        request: SandboxExecRequest,
    ) -> Result<SandboxExecResult, SandboxRuntimeError> {
        self.calls.lock().unwrap().push(RuntimeCall::Activate);
        lease.authorize_activation(zen_agent_domain::ExecutionMode::OneShot, &request)?;
        self.activate_started.notify_one();
        if self.block_activate {
            self.release_activate.notified().await;
        }
        let result = runtime_pop(&self.activate);
        if result.is_ok() {
            lease.mark_running()?;
        }
        result
    }
    async fn collect_successful_output_candidate(
        &self,
        _: &mut SandboxLease,
    ) -> Result<Option<zen_agent_domain::BrokeredOutputCandidateEvidence>, SandboxRuntimeError>
    {
        self.calls.lock().unwrap().push(RuntimeCall::CollectOutput);
        self.output_candidates
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(None))
    }
    async fn activate_process_session(
        &self,
        lease: &mut SandboxLease,
        request: SandboxExecRequest,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError> {
        self.calls.lock().unwrap().push(RuntimeCall::Activate);
        if !self.allow_process_session {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        lease.authorize_activation(zen_agent_domain::ExecutionMode::ProcessSession, &request)?;
        self.activate_started.notify_one();
        if self.block_activate {
            self.release_activate.notified().await;
        }
        lease.mark_running()?;
        ProcessSessionHandle::from_running_lease(
            zen_agent_domain::ProcessSessionId::new(),
            lease,
            "scripted-session".to_owned(),
            OffsetDateTime::now_utc(),
            1_048_576,
            65_536,
        )
    }
    async fn exchange(
        &self,
        _: &ProcessSessionHandle,
        request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        self.calls.lock().unwrap().push(RuntimeCall::Exchange);
        self.exchange_payloads
            .lock()
            .unwrap()
            .push(request.payload().to_vec());
        runtime_pop(&self.exchanges)
    }
    async fn terminate(
        &self,
        lease: &mut SandboxLease,
    ) -> Result<SandboxTermination, SandboxRuntimeError> {
        self.calls.lock().unwrap().push(RuntimeCall::Terminate);
        match runtime_pop(&self.terminate) {
            Ok(outcome) => {
                lease.mark_terminated();
                Ok(outcome)
            }
            Err(error) => Err(error),
        }
    }
    async fn reconcile(
        &self,
        _: ReconcileRequest,
    ) -> Result<ReconcileOutcome, SandboxRuntimeError> {
        self.calls.lock().unwrap().push(RuntimeCall::Reconcile);
        runtime_pop(&self.reconcile)
    }
    async fn reconcile_startup(
        &self,
        request: SandboxStartupReconcileRequest,
    ) -> Result<SandboxStartupReconcileReport, SandboxRuntimeError> {
        self.calls
            .lock()
            .unwrap()
            .push(RuntimeCall::ReconcileStartup);
        self.startup_requests.lock().unwrap().push(request);
        runtime_pop(&self.startup_reconcile)
    }
    async fn health(&self) -> BackendHealth {
        self.health.clone()
    }
}

pub(crate) struct Fixture {
    pub(crate) request: CoordinateExecutionRequest,
    pub(crate) lease: SandboxLease,
    pub(crate) intent: zen_agent_domain::ExecutionIntentRecord,
    pub(crate) prepared: zen_agent_domain::ExecutionIntentRecord,
    pub(crate) starting: zen_agent_domain::ExecutionIntentRecord,
    pub(crate) running: zen_agent_domain::ExecutionIntentRecord,
    pub(crate) succeeded: zen_agent_domain::ExecutionIntentRecord,
    pub(crate) failed: zen_agent_domain::ExecutionIntentRecord,
    pub(crate) ambiguous: zen_agent_domain::ExecutionIntentRecord,
}

pub(crate) fn fixture(cancellation: CancellationToken) -> Fixture {
    fixture_with_execution_mode_and_operation(
        ExecutionIdentity::new(),
        zen_agent_domain::ExecutionMode::OneShot,
        ProcessOperationKind::OpaqueShell,
        cancellation,
    )
}

pub(crate) fn one_shot_fixture_for_operation(
    operation: ProcessOperationKind,
    cancellation: CancellationToken,
) -> Fixture {
    fixture_with_execution_mode_and_operation(
        ExecutionIdentity::new(),
        zen_agent_domain::ExecutionMode::OneShot,
        operation,
        cancellation,
    )
}

pub(crate) fn fixture_with_execution(
    execution_id: ExecutionIdentity,
    cancellation: CancellationToken,
) -> Fixture {
    fixture_with_execution_mode_and_operation(
        execution_id,
        zen_agent_domain::ExecutionMode::OneShot,
        ProcessOperationKind::OpaqueShell,
        cancellation,
    )
}

pub(crate) fn process_fixture(cancellation: CancellationToken) -> Fixture {
    fixture_with_execution_mode_and_operation(
        ExecutionIdentity::new(),
        zen_agent_domain::ExecutionMode::ProcessSession,
        ProcessOperationKind::McpStdioServer,
        cancellation,
    )
}

fn fixture_with_execution_mode_and_operation(
    execution_id: ExecutionIdentity,
    mode: zen_agent_domain::ExecutionMode,
    operation: ProcessOperationKind,
    cancellation: CancellationToken,
) -> Fixture {
    let (origin, tool_name) = match operation {
        ProcessOperationKind::LocalSkillExecutable => {
            (ExecutionOrigin::LocalExecutable, "skill.fixture.run")
        }
        ProcessOperationKind::LocalPluginExecutable => {
            (ExecutionOrigin::LocalExecutable, "plugin.fixture.run")
        }
        ProcessOperationKind::McpStdioServer => (ExecutionOrigin::McpStdio, "mcp.docs.__connect"),
        _ => (ExecutionOrigin::LocalInteractive, "native.shell.run"),
    };
    let attestation = SandboxAttestation::new(
        BackendKind::Docker,
        "docker-27.3.1".to_owned(),
        controls(),
        Some(digest('9')),
        BackendGeneration::new(1).unwrap(),
        Vec::new(),
    )
    .unwrap();
    let argv: Vec<&str> = if operation == ProcessOperationKind::DocumentRender {
        vec!["/.zen-bundle/zen-agent-document-worker"]
    } else {
        vec!["/usr/bin/bash", "-lc", "exit 0"]
    };
    let mut plan_input = SandboxExecutionPlanInput {
        execution_id: execution_id.clone(),
        schema_revision: 1,
        policy_revision: "policy-v1".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        origin,
        tool_name: tool_name.to_owned(),
        tool_descriptor_digest: digest('1'),
        backend: BackendKind::Docker,
        backend_version: "docker-27.3.1".to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: binding("/workspace", 'a'),
        working_directory: binding("/workspace", 'a'),
        executable: binding("/usr/bin/bash", 'b'),
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(&argv, bytes_digest(&[]), 0)
            .unwrap(),
        mounts: vec![MountRule::new(
            binding("/workspace", 'a'),
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap()],
        network: zen_agent_domain::NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources: ResourceLimits::bounded_defaults(),
        process: ProcessPolicy {
            operation,
            mode,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: (mode == zen_agent_domain::ExecutionMode::ProcessSession)
            .then_some(60),
        normalized_action_digest: digest('2'),
        risk: RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.process"]).unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: controls(),
    };
    if operation == ProcessOperationKind::DocumentRender {
        plan_input.origin = ExecutionOrigin::RemoteHttp;
        plan_input.tool_name = "document.export".into();
        plan_input.policy_revision =
            zen_agent_domain::document_delivery::DOCUMENT_EXECUTION_POLICY.into();
        plan_input.session_id = uuid::Uuid::new_v4().to_string();
        plan_input.task_id = uuid::Uuid::new_v4().to_string();
        plan_input.authorization_root = binding("/private/export", 'a');
        plan_input.working_directory = binding("/private/export/input", 'b');
        plan_input.executable = binding("/private/export/workload/zen-agent-document-worker", 'c');
        plan_input.inputs = vec![binding("/private/export/input/report.json", 'd')];
        plan_input.mounts = vec![
            MountRule::new(
                plan_input.working_directory.clone(),
                "/input",
                MountAccess::ReadOnly,
                None,
                None,
            )
            .unwrap(),
            MountRule::new(
                plan_input.authorization_root.clone(),
                "/output",
                MountAccess::ReadWrite,
                Some(16 * 1024 * 1024),
                Some(22),
            )
            .unwrap(),
        ];
        plan_input.risk = RiskAssessment::new(
            [RiskClass::Read, RiskClass::ProcessExecute],
            ["sandbox.document_render"],
        )
        .unwrap();
        plan_input.resources = zen_agent_domain::document_delivery::document_resource_limits();
    }
    let plan = SandboxExecutionPlan::new(plan_input).unwrap();
    let exec = SandboxExecRequest::new(
        argv.iter().map(|value| (*value).to_owned()).collect(),
        Vec::new(),
        65_536,
    )
    .unwrap();
    let lease_nonce = LeaseNonce::parse("0123456789abcdef0123456789abcdef").unwrap();
    let owner_token = LeaseOwnerToken::parse("abcdef0123456789abcdef0123456789").unwrap();
    let evidence = PreparedSandboxEvidence::new(
        &plan,
        &attestation,
        SandboxPrepareRequest::new(
            SandboxLeaseId::parse("00000000-0000-4000-8000-000000000101").unwrap(),
            lease_nonce.clone(),
            owner_token.clone(),
        ),
        SandboxArtifactIdentity::parse("artifact-1").unwrap(),
        Vec::new(),
        plan.approved_resource_bindings()
            .into_iter()
            .enumerate()
            .map(|(index, binding)| {
                PreparedResourceBinding::new(binding.clone(), format!("handle-{index}")).unwrap()
            })
            .collect(),
    )
    .unwrap();
    let evidence_record = evidence.persistence_record().unwrap();
    let request_id = ScopedApprovalRequestId::new();
    let plan_digest = plan.execution_plan_digest().clone();
    let record = |state, revision, prepared_evidence, final_reason_code| {
        zen_agent_domain::ExecutionIntentRecord {
            execution_id: execution_id.clone(),
            effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
            request_id: request_id.clone(),
            grant_id: None,
            execution_plan_digest: plan_digest.clone(),
            grant_scope_digest: None,
            state,
            state_revision: revision,
            lease_nonce: lease_nonce.clone(),
            owner_token: owner_token.clone(),
            prepared_evidence,
            activation_attempted_at: (revision >= 2)
                .then_some(OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(2)),
            final_reason_code,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(revision as i64),
        }
    };
    let intent = record(ExecutionAuditState::Intent, 0, None, None);
    let prepared = record(
        ExecutionAuditState::Prepared,
        1,
        Some(evidence_record.clone()),
        None,
    );
    let starting = record(
        ExecutionAuditState::Starting,
        2,
        Some(evidence_record.clone()),
        None,
    );
    let running = record(
        ExecutionAuditState::Running,
        3,
        Some(evidence_record.clone()),
        None,
    );
    let succeeded = record(
        ExecutionAuditState::Succeeded,
        4,
        Some(evidence_record.clone()),
        None,
    );
    let failed = record(
        ExecutionAuditState::Failed,
        4,
        Some(evidence_record.clone()),
        Some("execution.nonzero_exit".to_owned()),
    );
    let ambiguous = record(
        ExecutionAuditState::StartAmbiguous,
        3,
        Some(evidence_record),
        Some("execution.start_ambiguous".to_owned()),
    );
    Fixture {
        request: CoordinateExecutionRequest {
            trusted_actor: None,
            authority: zen_agent_ports::ExecutionAuthority::Once { request_id },
            plan,
            exec,
            expected_grant_scope_digest: None,
            reusable_coverage: None,
            lease_nonce,
            owner_token,
            expected_breaker_epoch: 0,
            ttl_policy: ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap(),
            cancellation,
        },
        lease: SandboxLease::prepared(evidence),
        intent,
        prepared,
        starting,
        running,
        succeeded,
        failed,
        ambiguous,
    }
}

pub(crate) fn admitted() -> EffectAdmissionOutcome {
    EffectAdmissionOutcome::Admitted { epoch: 0 }
}

pub(crate) fn snapshot(health: AuditBreakerHealth, epoch: u64) -> EffectAdmissionSnapshot {
    EffectAdmissionSnapshot {
        health,
        epoch,
        unresolved_incidents: u64::from(health == AuditBreakerHealth::Open),
        reason_code: None,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn bytes_digest(bytes: &[u8]) -> SecurityDigest {
    use sha2::{Digest, Sha256};
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
}

fn binding(path: &str, fill: char) -> ResourceBinding {
    ResourceBinding::new(path, ResourceIdentity::snapshot(digest(fill)).unwrap()).unwrap()
}

fn controls() -> CapabilitySet {
    CapabilitySet::new([
        SandboxControl::ReadOnlyRoot,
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
        SandboxControl::NoNewPrivileges,
        SandboxControl::RunAsNonRoot,
    ])
}
