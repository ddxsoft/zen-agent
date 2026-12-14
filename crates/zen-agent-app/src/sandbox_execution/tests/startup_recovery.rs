use std::path::PathBuf;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    AuditBreakerHealth, BrokeredOutputStartupReconcileReport, ExecutionAuditState,
    ExecutionEffectKind, ExecutionIdentity, SandboxErrorCode, SandboxRuntimeError,
    SandboxStartupReconcileReport, SandboxStartupReconcileRequest, ScopedApprovalRequestId,
    SessionId, StartupClaimDisposition, StartupClaimOutcome, StartupRecoveryEntry, TaskId,
    ToolCallId,
};
use zen_agent_ports::{
    AdvanceExecutionOutcome, BreakerMutationOutcome, PendingBrokeredOutputBinding,
};

use super::output_broker::{fixture as output_fixture, OutputCall, ScriptedOutputBroker};
use super::support::{
    fixture, fixture_with_execution, snapshot, RecordingApprovalAuthorityStore, RuntimeCall,
    Script, ScriptedSandboxRuntime, StoreCall,
};
use crate::sandbox_execution::{
    CoordinatorErrorCode, CrashSafeExecutionCoordinator, EffectAdmissionGate,
};

const RECOVERY_FAILED: &str = "approval.execution_recovery_failed";

#[tokio::test]
async fn pending_output_binding_requires_a_recovery_broker() {
    let pending = output_fixture();
    let binding = PendingBrokeredOutputBinding::new(
        ScopedApprovalRequestId::new(),
        pending.candidate,
        "workspace-m6".to_owned(),
        PathBuf::from("/workspace"),
        SessionId(uuid::Uuid::new_v4()),
        TaskId(uuid::Uuid::new_v4()),
        ToolCallId(uuid::Uuid::new_v4()),
        None,
        "tool_prompt".to_owned(),
        time::OffsetDateTime::now_utc() + time::Duration::minutes(5),
    )
    .unwrap();
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(Vec::new())],
        Vec::new(),
    )
    .with_live_output_bindings(vec![binding]);
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let coordinator = CrashSafeExecutionCoordinator::new(
        store.clone(),
        runtime,
        Arc::new(EffectAdmissionGate::new()),
    );

    assert!(coordinator.recover_startup(256).await.is_err());
    assert!(store.calls().contains(&StoreCall::ListLiveOutput(256)));
}

#[tokio::test]
async fn pending_output_binding_is_forwarded_to_broker_inventory() {
    let pending = output_fixture();
    let candidate = pending.candidate;
    let binding = PendingBrokeredOutputBinding::new(
        ScopedApprovalRequestId::new(),
        candidate.clone(),
        "workspace-m6".to_owned(),
        PathBuf::from("/workspace"),
        SessionId(uuid::Uuid::new_v4()),
        TaskId(uuid::Uuid::new_v4()),
        ToolCallId(uuid::Uuid::new_v4()),
        None,
        "tool_prompt".to_owned(),
        time::OffsetDateTime::now_utc() + time::Duration::minutes(5),
    )
    .unwrap();
    let store =
        RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
            .with_startup_recovery(
                vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
                vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
                    snapshot(AuditBreakerHealth::Closed, 0),
                ))],
                vec![Script::Value(Vec::new()), Script::Value(Vec::new())],
                Vec::new(),
            )
            .with_live_output_bindings(vec![binding]);
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(complete_report(&[], 0, 0))]);
    let output = ScriptedOutputBroker::new(Vec::new());
    let coordinator =
        CrashSafeExecutionCoordinator::new(store, runtime, Arc::new(EffectAdmissionGate::new()))
            .with_output_broker(output.clone());

    let summary = coordinator.recover_startup(256).await.unwrap();

    assert!(summary.startup_complete);
    assert_eq!(
        output.reconciled_pending_sources(),
        vec![vec![candidate.source_execution_id().to_string()]]
    );
}

#[tokio::test]
async fn process_recovery_never_receives_output_apply_evidence() {
    let mut candidate = fixture(CancellationToken::new()).intent;
    candidate.effect_kind = ExecutionEffectKind::BrokeredOutputApply;
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(vec![candidate])],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate);

    let failure = coordinator.recover_startup(256).await.unwrap_err();

    assert_eq!(failure.summary().retained, 1);
    assert!(runtime.calls().is_empty());
    assert!(store.calls().contains(&StoreCall::OpenBreaker));
}

#[tokio::test]
async fn output_recovery_is_dispatched_only_to_output_broker_and_never_replays_apply() {
    let output_request = output_fixture();
    let mut candidate = fixture(CancellationToken::new()).prepared;
    candidate.execution_id = output_request.execution_id.clone();
    candidate.effect_kind = ExecutionEffectKind::BrokeredOutputApply;
    candidate.execution_plan_digest = output_request.plan.execution_plan_digest().clone();
    candidate.prepared_evidence = Some(
        output_request
            .candidate
            .persistence_record(
                &candidate.execution_id,
                &candidate.execution_plan_digest,
                &candidate.lease_nonce,
                &candidate.owner_token,
            )
            .unwrap(),
    );
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        vec![Script::Value(AdvanceExecutionOutcome::Advanced(terminal(
            candidate.clone(),
            ExecutionAuditState::Aborted,
        )))],
        Vec::new(),
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(vec![candidate]), Script::Value(Vec::new())],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(complete_report(&[], 0, 0))]);
    let output = ScriptedOutputBroker::new(Vec::new()).with_reconcile(vec![Ok(
        BrokeredOutputStartupReconcileReport::new(1, 1, 0, 0).unwrap(),
    )]);
    let coordinator = CrashSafeExecutionCoordinator::new(
        store,
        runtime.clone(),
        Arc::new(EffectAdmissionGate::new()),
    )
    .with_output_broker(output.clone());

    let summary = coordinator.recover_startup(256).await.unwrap();

    assert_eq!(summary.recovered, 1);
    assert_eq!(summary.disposed_unclaimed, 1);
    assert_eq!(output.calls(), [OutputCall::Reconcile]);
    assert_eq!(runtime.calls(), [RuntimeCall::ReconcileStartup]);
    assert!(runtime.startup_requests()[0].entries().is_empty());
}

#[tokio::test]
async fn output_starting_recovery_is_ambiguous_opens_breaker_and_never_replays_apply() {
    let output_request = output_fixture();
    let mut candidate = fixture(CancellationToken::new()).starting;
    candidate.execution_id = output_request.execution_id.clone();
    candidate.effect_kind = ExecutionEffectKind::BrokeredOutputApply;
    candidate.execution_plan_digest = output_request.plan.execution_plan_digest().clone();
    candidate.prepared_evidence = Some(
        output_request
            .candidate
            .persistence_record(
                &candidate.execution_id,
                &candidate.execution_plan_digest,
                &candidate.lease_nonce,
                &candidate.owner_token,
            )
            .unwrap(),
    );
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        vec![Script::Value(AdvanceExecutionOutcome::Advanced(terminal(
            candidate.clone(),
            ExecutionAuditState::StartAmbiguous,
        )))],
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(vec![candidate])],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(complete_report(&[], 0, 0))]);
    let output = ScriptedOutputBroker::new(Vec::new()).with_reconcile(vec![Ok(
        BrokeredOutputStartupReconcileReport::new(1, 0, 1, 0).unwrap(),
    )]);
    let coordinator = CrashSafeExecutionCoordinator::new(
        store.clone(),
        runtime,
        Arc::new(EffectAdmissionGate::new()),
    )
    .with_output_broker(output.clone());

    let failure = coordinator.recover_startup(256).await.unwrap_err();

    assert_eq!(failure.summary().recovered, 1);
    assert!(failure.summary().breaker_open);
    assert_eq!(output.calls(), [OutputCall::Reconcile]);
    assert!(store.calls().contains(&StoreCall::OpenBreaker));
}

#[tokio::test]
async fn output_recovery_rejects_report_that_did_not_discard_prepared_candidate() {
    let output_request = output_fixture();
    let mut candidate = fixture(CancellationToken::new()).prepared;
    candidate.execution_id = output_request.execution_id.clone();
    candidate.effect_kind = ExecutionEffectKind::BrokeredOutputApply;
    candidate.execution_plan_digest = output_request.plan.execution_plan_digest().clone();
    candidate.prepared_evidence = Some(
        output_request
            .candidate
            .persistence_record(
                &candidate.execution_id,
                &candidate.execution_plan_digest,
                &candidate.lease_nonce,
                &candidate.owner_token,
            )
            .unwrap(),
    );
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(vec![candidate])],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(complete_report(&[], 0, 0))]);
    let output = ScriptedOutputBroker::new(Vec::new()).with_reconcile(vec![Ok(
        BrokeredOutputStartupReconcileReport::new(1, 0, 0, 0).unwrap(),
    )]);
    let coordinator = CrashSafeExecutionCoordinator::new(
        store.clone(),
        runtime,
        Arc::new(EffectAdmissionGate::new()),
    )
    .with_output_broker(output.clone());

    let failure = coordinator.recover_startup(256).await.unwrap_err();

    assert_eq!(failure.summary().recovered, 0);
    assert_eq!(failure.summary().retained, 1);
    assert_eq!(output.calls(), [OutputCall::Reconcile]);
    assert!(store.advance_commands().is_empty());
    assert!(store.calls().contains(&StoreCall::OpenBreaker));
}

fn startup_request(
    records: &[zen_agent_domain::ExecutionIntentRecord],
) -> SandboxStartupReconcileRequest {
    SandboxStartupReconcileRequest::new(
        records
            .iter()
            .map(|record| match record.state {
                ExecutionAuditState::Intent => {
                    StartupRecoveryEntry::intent(record.execution_id.clone())
                }
                ExecutionAuditState::Prepared
                | ExecutionAuditState::Starting
                | ExecutionAuditState::Running => StartupRecoveryEntry::claimed(
                    record
                        .prepared_evidence
                        .as_ref()
                        .unwrap()
                        .restore_reconcile_request(
                            &record.execution_id,
                            &record.execution_plan_digest,
                            &record.lease_nonce,
                            &record.owner_token,
                        )
                        .unwrap(),
                ),
                state => panic!("unexpected recovery state: {state:?}"),
            })
            .collect(),
    )
    .unwrap()
}

fn complete_report(
    records: &[zen_agent_domain::ExecutionIntentRecord],
    disposed_containers: u64,
    disposed_filesystems: u64,
) -> SandboxStartupReconcileReport {
    let request = startup_request(records);
    let outcomes = records
        .iter()
        .filter(|record| record.state != ExecutionAuditState::Intent)
        .map(|record| {
            StartupClaimOutcome::new(
                record.execution_id.clone(),
                StartupClaimDisposition::NotFound,
            )
        })
        .collect();
    SandboxStartupReconcileReport::new(
        &request,
        outcomes,
        disposed_containers,
        disposed_filesystems,
        disposed_containers,
        disposed_filesystems,
    )
    .unwrap()
}

fn terminal(
    mut record: zen_agent_domain::ExecutionIntentRecord,
    state: ExecutionAuditState,
) -> zen_agent_domain::ExecutionIntentRecord {
    record.state = state;
    record.state_revision += 1;
    record.final_reason_code = Some(
        match state {
            ExecutionAuditState::StartAmbiguous => "execution.start_ambiguous",
            _ => "approval.execution_recovered_aborted",
        }
        .to_owned(),
    );
    record
}

#[tokio::test]
async fn startup_recovery_applies_state_specific_terminal_dispositions() {
    let fixture = fixture(CancellationToken::new());
    let cases = [
        (fixture.intent, ExecutionAuditState::Aborted),
        (fixture.prepared, ExecutionAuditState::Aborted),
        (fixture.starting, ExecutionAuditState::StartAmbiguous),
        (fixture.running, ExecutionAuditState::Aborted),
    ];

    for (candidate, expected_state) in cases {
        let observed_state = candidate.state;
        let store = RecordingApprovalAuthorityStore::new(
            Vec::new(),
            Vec::new(),
            vec![Script::Value(AdvanceExecutionOutcome::Advanced(terminal(
                candidate.clone(),
                expected_state,
            )))],
            Vec::new(),
        )
        .with_startup_recovery(
            vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
            vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
                snapshot(AuditBreakerHealth::Closed, 0),
            ))],
            vec![
                Script::Value(vec![candidate.clone()]),
                Script::Value(Vec::new()),
            ],
            Vec::new(),
        );
        let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
            .with_startup_reconcile(vec![Ok(complete_report(&[candidate], 2, 3))]);
        let gate = Arc::new(EffectAdmissionGate::new());
        let coordinator =
            CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate.clone());

        let summary = coordinator.recover_startup(256).await.unwrap();

        assert_eq!(summary.scanned, 1);
        assert_eq!(summary.recovered, 1);
        assert_eq!(summary.retained, 0);
        assert_eq!(summary.disposed_unclaimed, 5);
        assert!(!summary.breaker_open);
        assert!(!summary.more_work);
        assert!(summary.startup_complete);
        assert!(gate.effects_admitted());
        assert_eq!(runtime.calls(), vec![RuntimeCall::ReconcileStartup]);
        assert_eq!(runtime.startup_requests().len(), 1);
        assert!(store.calls().contains(&StoreCall::Advance(expected_state)));
        let command = store.advance_commands().pop().unwrap();
        assert_eq!(command.expected_state, observed_state);
        assert_eq!(command.activation_admission_epoch, None);
    }
}

#[tokio::test]
async fn startup_recovery_identity_mismatch_is_retained_and_fails_closed() {
    let mut candidate = fixture(CancellationToken::new()).prepared;
    candidate.execution_plan_digest =
        zen_agent_domain::SecurityDigest::parse(format!("sha256:{}", "e".repeat(64))).unwrap();
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(vec![candidate])],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    let coordinator =
        CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate.clone());

    let failure = coordinator.recover_startup(256).await.unwrap_err();

    assert_eq!(
        failure.error().code(),
        CoordinatorErrorCode::AuditUnavailable
    );
    assert_eq!(failure.summary().scanned, 1);
    assert_eq!(failure.summary().retained, 1);
    assert!(!failure.summary().startup_complete);
    assert!(!gate.effects_admitted());
    assert!(runtime.calls().is_empty());
    assert!(store.calls().contains(&StoreCall::OpenBreaker));
    let command = store.breaker_commands().pop().unwrap();
    assert_eq!(command.reason_code, RECOVERY_FAILED);
    assert_eq!(command.execution_id, None);
    assert_eq!(command.attempted_terminal_state, None);
}

#[tokio::test]
async fn startup_recovery_runtime_uncertainty_retains_batch_and_fails_closed() {
    let candidate = fixture(CancellationToken::new()).intent;
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(vec![candidate])],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::ReconcileFailed,
        ))]);
    let gate = Arc::new(EffectAdmissionGate::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate);

    let failure = coordinator.recover_startup(1).await.unwrap_err();

    assert_eq!(failure.summary().retained, 1);
    assert_eq!(runtime.calls(), vec![RuntimeCall::ReconcileStartup]);
    assert!(store.calls().contains(&StoreCall::OpenBreaker));
}

#[tokio::test]
async fn startup_recovery_rejects_a_report_bound_to_another_claim_batch() {
    let candidate =
        fixture_with_execution(ExecutionIdentity::new(), CancellationToken::new()).prepared;
    let other = fixture_with_execution(ExecutionIdentity::new(), CancellationToken::new()).prepared;
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(vec![candidate])],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(complete_report(&[other], 0, 0))]);
    let gate = Arc::new(EffectAdmissionGate::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store.clone(), runtime, gate.clone());

    let failure = coordinator.recover_startup(256).await.unwrap_err();

    assert_eq!(failure.summary().retained, 1);
    assert_eq!(store.advance_commands().len(), 0);
    assert_eq!(store.breaker_commands()[0].reason_code, RECOVERY_FAILED);
    assert!(!gate.effects_admitted());
}

#[tokio::test]
async fn startup_recovery_terminal_audit_failure_blocks_the_process_and_retains_the_row() {
    let candidate = fixture(CancellationToken::new()).intent;
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        vec![Script::Fail("terminal audit unavailable")],
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(vec![candidate.clone()])],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(complete_report(&[candidate], 0, 0))]);
    let gate = Arc::new(EffectAdmissionGate::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store.clone(), runtime, gate.clone());

    let failure = coordinator.recover_startup(256).await.unwrap_err();

    assert_eq!(failure.summary().recovered, 0);
    assert_eq!(failure.summary().retained, 1);
    assert_eq!(store.breaker_commands()[0].reason_code, RECOVERY_FAILED);
    assert!(!gate.effects_admitted());
}

#[tokio::test]
async fn startup_recovery_conflict_reloads_once_and_accepts_a_terminal_winner() {
    let candidate = fixture(CancellationToken::new()).intent;
    let winner = terminal(candidate.clone(), ExecutionAuditState::Aborted);
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        vec![Script::Value(AdvanceExecutionOutcome::Conflict)],
        Vec::new(),
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![
            Script::Value(vec![candidate.clone()]),
            Script::Value(Vec::new()),
        ],
        vec![Script::Value(Some(winner))],
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(complete_report(&[candidate], 0, 0))]);
    let gate = Arc::new(EffectAdmissionGate::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store.clone(), runtime, gate);

    let summary = coordinator.recover_startup(256).await.unwrap();

    assert_eq!(summary.recovered, 1);
    assert_eq!(
        store
            .calls()
            .into_iter()
            .filter(|call| *call == StoreCall::GetExecution)
            .count(),
        1
    );
}

#[tokio::test]
async fn clean_recovery_with_an_open_breaker_finishes_startup_but_denies_execution() {
    let fixture = fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(
            zen_agent_ports::EffectAdmissionOutcome::Open(snapshot(AuditBreakerHealth::Open, 7)),
        )],
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Open, 7))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Open, 7),
        ))],
        vec![Script::Value(Vec::new()), Script::Value(Vec::new())],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(complete_report(&[], 0, 0))]);
    let gate = Arc::new(EffectAdmissionGate::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime.clone(), gate);

    let summary = coordinator.recover_startup(256).await.unwrap();
    assert!(summary.breaker_open);
    assert!(summary.startup_complete);

    let error = coordinator
        .execute_one_shot(fixture.request)
        .await
        .unwrap_err();
    assert_eq!(error.code(), CoordinatorErrorCode::AdmissionDenied);
    assert_eq!(runtime.calls(), vec![RuntimeCall::ReconcileStartup]);
}

#[tokio::test]
async fn startup_health_conflict_stops_before_runtime_reconciliation() {
    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Open, 1),
        ))],
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::Conflict(snapshot(
            AuditBreakerHealth::Unknown,
            1,
        )))],
        Vec::new(),
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let coordinator = CrashSafeExecutionCoordinator::new(
        store.clone(),
        runtime.clone(),
        Arc::new(EffectAdmissionGate::new()),
    );

    let failure = coordinator.recover_startup(256).await.unwrap_err();

    assert_eq!(failure.error().reason_code(), RECOVERY_FAILED);
    assert!(runtime.calls().is_empty());
    assert!(!store
        .calls()
        .iter()
        .any(|call| matches!(call, StoreCall::ListRecovery(_))));
}

#[tokio::test]
async fn startup_recovery_is_bounded_and_requires_an_empty_follow_up_query() {
    let mut candidates = Vec::new();
    for _ in 0..257 {
        candidates.push(
            fixture_with_execution(ExecutionIdentity::new(), CancellationToken::new()).intent,
        );
    }
    let first_page = candidates[..256].to_vec();
    let last = candidates[256].clone();
    let advances = candidates
        .iter()
        .cloned()
        .map(|candidate| {
            Script::Value(AdvanceExecutionOutcome::Advanced(terminal(
                candidate,
                ExecutionAuditState::Aborted,
            )))
        })
        .collect();
    let store = RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), advances, Vec::new())
        .with_startup_recovery(
            vec![
                Script::Value(snapshot(AuditBreakerHealth::Closed, 0)),
                Script::Value(snapshot(AuditBreakerHealth::Closed, 0)),
            ],
            vec![
                Script::Value(BreakerMutationOutcome::AlreadyApplied(snapshot(
                    AuditBreakerHealth::Closed,
                    0,
                ))),
                Script::Value(BreakerMutationOutcome::AlreadyApplied(snapshot(
                    AuditBreakerHealth::Closed,
                    0,
                ))),
            ],
            vec![
                Script::Value(first_page.clone()),
                Script::Value(vec![last.clone()]),
                Script::Value(vec![last.clone()]),
                Script::Value(Vec::new()),
            ],
            Vec::new(),
        );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![
            Ok(complete_report(&first_page, 0, 0)),
            Ok(complete_report(&[last], 0, 0)),
        ]);
    let gate = Arc::new(EffectAdmissionGate::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store.clone(), runtime, gate.clone());

    let first = coordinator.recover_startup(256).await.unwrap();
    assert_eq!(first.recovered, 256);
    assert!(first.more_work);
    assert!(!first.startup_complete);
    assert!(!gate.effects_admitted());

    let second = coordinator.recover_startup(256).await.unwrap();
    assert_eq!(second.recovered, 1);
    assert!(!second.more_work);
    assert!(second.startup_complete);
    assert!(gate.effects_admitted());
    assert_eq!(
        store
            .calls()
            .into_iter()
            .filter(|call| matches!(call, StoreCall::Advance(_)))
            .count(),
        257
    );
}

#[tokio::test]
async fn startup_recovery_rejects_limits_outside_the_contract_without_port_calls() {
    let store =
        RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let coordinator = CrashSafeExecutionCoordinator::new(
        store.clone(),
        runtime.clone(),
        Arc::new(EffectAdmissionGate::new()),
    );

    assert_eq!(
        coordinator
            .recover_startup(0)
            .await
            .unwrap_err()
            .error()
            .code(),
        CoordinatorErrorCode::StateConflict
    );
    assert_eq!(
        coordinator
            .recover_startup(257)
            .await
            .unwrap_err()
            .error()
            .code(),
        CoordinatorErrorCode::StateConflict
    );
    assert!(store.calls().is_empty());
    assert!(runtime.calls().is_empty());
}

#[tokio::test]
async fn reopened_sqlite_intent_is_aborted_only_after_startup_inventory_succeeds() {
    use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteApprovalAuthorityStore};
    use zen_agent_domain::{
        ApprovalRequestLifecycle, ApprovalScope, BackendKind, ExecutionOrigin, RiskClass,
        ScopedApprovalRequestRecord, SessionId, TaskId,
    };
    use zen_agent_ports::{
        ApprovalAuthorityStorePort, ApprovalDecision, BeginExecutionIntentCommand,
        BeginExecutionIntentOutcome, CreateScopedApprovalOutcome, DecideScopedApprovalCommand,
        DecideScopedApprovalOutcome, ExecutionAuthority,
    };

    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("startup-recovery.db");
    migrate_approval_authority_v0200(&database).await.unwrap();
    let policy = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    let store = SqliteApprovalAuthorityStore::connect_v0200_fenced(&database, policy.clone())
        .await
        .unwrap();
    assert!(matches!(
        store
            .verify_startup_audit_health(0, time::OffsetDateTime::UNIX_EPOCH)
            .await
            .unwrap(),
        BreakerMutationOutcome::AlreadyApplied(_)
    ));
    let fixture = fixture(CancellationToken::new());
    let request_id = match &fixture.request.authority {
        ExecutionAuthority::Once { request_id } => request_id.clone(),
        ExecutionAuthority::Reusable { .. } => panic!("fixture must use once authority"),
    };
    let now = time::OffsetDateTime::UNIX_EPOCH;
    let approval = ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: request_id.clone(),
        requested_execution_id: fixture.request.plan.execution_id().clone(),
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        turn_id: format!("turn-{}", uuid::Uuid::new_v4()),
        tool_call_id: format!("call-{}", uuid::Uuid::new_v4()),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: "native.shell.run".to_owned(),
        tool_descriptor_digest: zen_agent_domain::SecurityDigest::parse(format!(
            "sha256:{}",
            "1".repeat(64)
        ))
        .unwrap(),
        risk_classes: [RiskClass::ProcessExecute].into_iter().collect(),
        reason_codes: ["approval.required".to_owned()].into_iter().collect(),
        summary: zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
            "native.shell.run",
            &fixture.request.plan.execution_plan_digest().clone(),
            None,
        )
        .unwrap(),
        backend: BackendKind::Docker,
        execution_plan_digest: fixture.request.plan.execution_plan_digest().clone(),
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
    assert!(matches!(
        store.create_scoped_request(approval.clone()).await.unwrap(),
        CreateScopedApprovalOutcome::Created(_)
    ));
    assert!(matches!(
        store
            .decide_scoped_request(DecideScopedApprovalCommand {
                trust_binding: None,
                trusted_actor: None,
                request_id,
                expected_updated_at: approval.updated_at,
                decision: ApprovalDecision::Approve,
                selected_scope: approval.requested_scope,
                actor: "operator-a".to_owned(),
                note: "approve once".to_owned(),
                ttl_policy: policy.clone(),
                now: now + time::Duration::seconds(1),
            })
            .await
            .unwrap(),
        DecideScopedApprovalOutcome::Resolved(_)
    ));
    let intent = match store
        .begin_execution_intent(BeginExecutionIntentCommand {
            trusted_actor: None,
            authority: fixture.request.authority,
            execution_id: fixture.request.plan.execution_id().clone(),
            effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
            execution_plan_digest: fixture.request.plan.execution_plan_digest().clone(),
            expected_grant_scope_digest: None,
            reusable_coverage: None,
            lease_nonce: fixture.request.lease_nonce,
            owner_token: fixture.request.owner_token,
            expected_breaker_epoch: 0,
            ttl_policy: policy.clone(),
            now: now + time::Duration::seconds(2),
        })
        .await
        .unwrap()
    {
        BeginExecutionIntentOutcome::Created(intent) => intent,
        outcome => panic!("intent not created: {outcome:?}"),
    };
    drop(store);

    let reopened = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&database, policy)
            .await
            .unwrap(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(complete_report(
            std::slice::from_ref(&intent),
            0,
            1,
        ))]);
    let coordinator = CrashSafeExecutionCoordinator::new(
        reopened.clone(),
        runtime.clone(),
        Arc::new(EffectAdmissionGate::new()),
    );

    let summary = coordinator.recover_startup(256).await.unwrap();

    assert_eq!(summary.recovered, 1);
    assert!(summary.startup_complete);
    assert_eq!(runtime.calls(), vec![RuntimeCall::ReconcileStartup]);
    let recovered = reopened
        .get_execution_intent(&intent.execution_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recovered.state, ExecutionAuditState::Aborted);
    assert_eq!(
        recovered.final_reason_code.as_deref(),
        Some("approval.execution_recovered_aborted")
    );
}
