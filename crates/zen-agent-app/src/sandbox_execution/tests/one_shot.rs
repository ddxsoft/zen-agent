use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    AuditBreakerHealth, BackendGeneration, BrokeredOutputCandidateEvidence, ExecutionAuditState,
    ReconcileOutcome, SandboxArtifactIdentity, SandboxErrorCode, SandboxExecResult,
    SandboxRuntimeError, SandboxTermination, SecurityDigest,
};
use zen_agent_ports::{
    AdvanceExecutionOutcome, BeginExecutionIntentOutcome, BreakerMutationOutcome,
    EffectAdmissionOutcome,
};

use super::super::{CoordinatorErrorCode, CrashSafeExecutionCoordinator, EffectAdmissionGate};
use super::output_broker::{OutputCall, ScriptedOutputBroker};
use super::support::{
    admitted, fixture, fixture_with_execution, snapshot, RecordingApprovalAuthorityStore,
    RuntimeCall, Script, ScriptedSandboxRuntime, StoreCall,
};

fn ready_gate() -> Arc<EffectAdmissionGate> {
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    gate
}

#[tokio::test]
async fn startup_recovery_incomplete_denies_before_any_port_call() {
    let fixture = fixture(CancellationToken::new());
    let store =
        RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let coordinator = CrashSafeExecutionCoordinator::new(
        store.clone(),
        runtime.clone(),
        Arc::new(EffectAdmissionGate::new()),
    );

    let error = coordinator
        .execute_one_shot(fixture.request)
        .await
        .unwrap_err();

    assert_eq!(error.code(), CoordinatorErrorCode::RecoveryRequired);
    assert!(store.calls().is_empty());
    assert!(runtime.calls().is_empty());
}

#[tokio::test]
async fn admission_denied_or_unknown_never_prepares_or_activates() {
    for admission in [
        EffectAdmissionOutcome::Open(snapshot(AuditBreakerHealth::Open, 0)),
        EffectAdmissionOutcome::Unknown(snapshot(AuditBreakerHealth::Unknown, 0)),
        EffectAdmissionOutcome::EpochChanged(snapshot(AuditBreakerHealth::Closed, 1)),
    ] {
        let fixture = fixture(CancellationToken::new());
        let store = RecordingApprovalAuthorityStore::new(
            vec![Script::Value(admission)],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let coordinator =
            CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());

        let error = coordinator
            .execute_one_shot(fixture.request)
            .await
            .unwrap_err();

        assert_eq!(error.code(), CoordinatorErrorCode::AdmissionDenied);
        assert_eq!(store.calls(), [StoreCall::Admission]);
        assert!(runtime.calls().is_empty());
    }
}

#[tokio::test]
async fn duplicate_intents_never_call_the_runtime() {
    for (state, expected) in [
        (
            ExecutionAuditState::Intent,
            CoordinatorErrorCode::RecoveryRequired,
        ),
        (
            ExecutionAuditState::Prepared,
            CoordinatorErrorCode::RecoveryRequired,
        ),
        (
            ExecutionAuditState::Starting,
            CoordinatorErrorCode::RecoveryRequired,
        ),
        (
            ExecutionAuditState::Succeeded,
            CoordinatorErrorCode::AlreadyRecorded,
        ),
        (
            ExecutionAuditState::Failed,
            CoordinatorErrorCode::AlreadyRecorded,
        ),
    ] {
        let fixture = fixture(CancellationToken::new());
        let mut duplicate = fixture.intent.clone();
        duplicate.state = state;
        let store = RecordingApprovalAuthorityStore::new(
            vec![Script::Value(admitted())],
            vec![Script::Value(BeginExecutionIntentOutcome::Duplicate(
                duplicate,
            ))],
            Vec::new(),
            Vec::new(),
        );
        let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let coordinator =
            CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());

        let error = coordinator
            .execute_one_shot(fixture.request)
            .await
            .unwrap_err();

        assert_eq!(error.code(), expected);
        assert_eq!(store.calls(), [StoreCall::Admission, StoreCall::Begin]);
        assert!(runtime.calls().is_empty());
    }
}

#[tokio::test]
async fn successful_one_shot_cleans_before_recording_success() {
    let fixture = fixture(CancellationToken::new());
    let output = SandboxExecResult::new(0, b"ok".to_vec(), Vec::new(), false, 1024).unwrap();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.succeeded.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(output.clone())],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    );
    let coordinator =
        CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());

    let result = coordinator.execute_one_shot(fixture.request).await.unwrap();

    assert_eq!(result.execution.state, ExecutionAuditState::Succeeded);
    assert_eq!(result.output, output);
    assert!(result.output_candidate.is_none());
    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::CollectOutput,
            RuntimeCall::Terminate
        ]
    );
    assert_eq!(
        store.calls(),
        [
            StoreCall::Admission,
            StoreCall::Begin,
            StoreCall::Advance(ExecutionAuditState::Prepared),
            StoreCall::Admission,
            StoreCall::Advance(ExecutionAuditState::Starting),
            StoreCall::Advance(ExecutionAuditState::Running),
            StoreCall::Advance(ExecutionAuditState::Succeeded),
        ]
    );
}

#[tokio::test]
async fn successful_one_shot_propagates_candidate_collected_before_termination() {
    let fixture = fixture(CancellationToken::new());
    let source_execution_id = fixture.request.plan.execution_id().clone();
    let candidate = BrokeredOutputCandidateEvidence::new(
        source_execution_id.clone(),
        SecurityDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap(),
        SandboxArtifactIdentity::parse(format!("docker-output-v1:{source_execution_id}")).unwrap(),
        SecurityDigest::parse(format!("sha256:{}", "b".repeat(64))).unwrap(),
        BackendGeneration::new(1).unwrap(),
        1,
        1024,
    )
    .unwrap();
    let output = SandboxExecResult::new(0, b"ok".to_vec(), Vec::new(), false, 1024).unwrap();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.succeeded.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(output)],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_output_candidates(vec![Ok(Some(candidate.clone()))]);
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime.clone(), ready_gate());

    let result = coordinator.execute_one_shot(fixture.request).await.unwrap();

    assert_eq!(result.output_candidate, Some(candidate));
    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::CollectOutput,
            RuntimeCall::Terminate,
        ]
    );
}

#[tokio::test]
async fn terminal_audit_failure_discards_a_collected_candidate_before_failing_closed() {
    let fixture = fixture(CancellationToken::new());
    let source_execution_id = fixture.request.plan.execution_id().clone();
    let candidate = BrokeredOutputCandidateEvidence::new(
        source_execution_id.clone(),
        SecurityDigest::parse(format!("sha256:{}", "c".repeat(64))).unwrap(),
        SandboxArtifactIdentity::parse(format!("docker-output-v1:{source_execution_id}")).unwrap(),
        SecurityDigest::parse(format!("sha256:{}", "d".repeat(64))).unwrap(),
        BackendGeneration::new(1).unwrap(),
        1,
        1024,
    )
    .unwrap();
    let gate = ready_gate();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
            Script::Fail("terminal audit unavailable"),
        ],
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(SandboxExecResult::new(
            0,
            Vec::new(),
            Vec::new(),
            false,
            1024,
        )
        .unwrap())],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_output_candidates(vec![Ok(Some(candidate))]);
    let output = ScriptedOutputBroker::new(Vec::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime, gate.clone())
        .with_output_broker(output.clone());

    let error = coordinator
        .execute_one_shot(fixture.request)
        .await
        .unwrap_err();

    assert_eq!(error.code(), CoordinatorErrorCode::AuditUnavailable);
    assert_eq!(output.calls(), [OutputCall::Discard]);
    assert!(!gate.effects_admitted());
}

#[tokio::test]
async fn termination_failure_discards_a_collected_candidate_before_failing_closed() {
    let fixture = fixture(CancellationToken::new());
    let source_execution_id = fixture.request.plan.execution_id().clone();
    let candidate = BrokeredOutputCandidateEvidence::new(
        source_execution_id.clone(),
        SecurityDigest::parse(format!("sha256:{}", "e".repeat(64))).unwrap(),
        SandboxArtifactIdentity::parse(format!("docker-output-v1:{source_execution_id}")).unwrap(),
        SecurityDigest::parse(format!("sha256:{}", "f".repeat(64))).unwrap(),
        BackendGeneration::new(1).unwrap(),
        1,
        1024,
    )
    .unwrap();
    let gate = ready_gate();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
        ],
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(SandboxExecResult::new(
            0,
            Vec::new(),
            Vec::new(),
            false,
            1024,
        )
        .unwrap())],
        vec![Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::TerminationFailed,
        ))],
        Vec::new(),
    )
    .with_output_candidates(vec![Ok(Some(candidate))]);
    let output = ScriptedOutputBroker::new(Vec::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime, gate.clone())
        .with_output_broker(output.clone());

    let error = coordinator
        .execute_one_shot(fixture.request)
        .await
        .unwrap_err();

    assert_eq!(error.code(), CoordinatorErrorCode::AuditUnavailable);
    assert_eq!(error.reason_code(), "approval.execution_cleanup_failed");
    assert_eq!(output.calls(), [OutputCall::Discard]);
    assert!(!gate.effects_admitted());
}

#[tokio::test]
async fn prepare_error_records_aborted_without_activation() {
    let fixture = fixture(CancellationToken::new());
    let mut aborted = fixture.intent.clone();
    aborted.state = ExecutionAuditState::Aborted;
    aborted.state_revision = 1;
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![Script::Value(AdvanceExecutionOutcome::Advanced(aborted))],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Err(zen_agent_domain::SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))],
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    let coordinator =
        CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());

    let error = coordinator
        .execute_one_shot(fixture.request)
        .await
        .unwrap_err();

    assert_eq!(
        error.code(),
        CoordinatorErrorCode::Runtime(SandboxErrorCode::BackendUnavailable)
    );
    assert_eq!(runtime.calls(), [RuntimeCall::Prepare]);
    assert_eq!(
        store.calls(),
        [
            StoreCall::Admission,
            StoreCall::Begin,
            StoreCall::Advance(ExecutionAuditState::Aborted)
        ]
    );
}

#[tokio::test]
async fn uncertain_prepare_cleanup_retains_intent_and_blocks_admission() {
    let fixture = fixture(CancellationToken::new());
    let mut aborted = fixture.intent.clone();
    aborted.state = ExecutionAuditState::Aborted;
    aborted.state_revision = 1;
    let gate = ready_gate();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![Script::Value(AdvanceExecutionOutcome::Advanced(aborted))],
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Err(zen_agent_domain::SandboxRuntimeError::from_code(
            SandboxErrorCode::ReconcileFailed,
        ))],
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    let coordinator =
        CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate.clone());

    let error = coordinator
        .execute_one_shot(fixture.request)
        .await
        .unwrap_err();

    assert_eq!(error.code(), CoordinatorErrorCode::AuditUnavailable);
    assert!(!gate.effects_admitted());
    assert_eq!(runtime.calls(), [RuntimeCall::Prepare]);
    assert_eq!(
        store.calls(),
        [
            StoreCall::Admission,
            StoreCall::Begin,
            StoreCall::OpenBreaker
        ]
    );
}

#[tokio::test]
async fn cancellation_during_prepare_awaits_and_cleans_the_returned_lease() {
    let cancellation = CancellationToken::new();
    let fixture = fixture(cancellation.clone());
    let mut aborted = fixture.intent.clone();
    aborted.state = ExecutionAuditState::Aborted;
    aborted.state_revision = 1;
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![Script::Value(AdvanceExecutionOutcome::Advanced(aborted))],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        Vec::new(),
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_blocked_prepare();
    let started = runtime.prepare_started.notified();
    tokio::pin!(started);
    let coordinator =
        CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());
    let task = tokio::spawn(async move { coordinator.execute_one_shot(fixture.request).await });

    started.await;
    cancellation.cancel();
    runtime.release_prepare.notify_one();
    let error = task.await.unwrap().unwrap_err();

    assert_eq!(error.code(), CoordinatorErrorCode::StateConflict);
    assert_eq!(
        runtime.calls(),
        [RuntimeCall::Prepare, RuntimeCall::Terminate]
    );
    assert!(!runtime.calls().contains(&RuntimeCall::Activate));
}

#[tokio::test]
async fn starting_conflict_or_already_applied_cleans_without_activation() {
    for already_applied in [false, true] {
        let fixture = fixture(CancellationToken::new());
        let outcome = if already_applied {
            AdvanceExecutionOutcome::AlreadyApplied(fixture.starting.clone())
        } else {
            AdvanceExecutionOutcome::Conflict
        };
        let mut aborted = fixture.prepared.clone();
        aborted.state = ExecutionAuditState::Aborted;
        aborted.state_revision += 1;
        let mut advances = vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(outcome),
        ];
        if !already_applied {
            advances.push(Script::Value(AdvanceExecutionOutcome::Advanced(aborted)));
        }
        let store = RecordingApprovalAuthorityStore::new(
            vec![Script::Value(admitted()), Script::Value(admitted())],
            vec![Script::Value(BeginExecutionIntentOutcome::Created(
                fixture.intent.clone(),
            ))],
            advances,
            Vec::new(),
        );
        let runtime = ScriptedSandboxRuntime::new(
            vec![Ok(fixture.lease)],
            Vec::new(),
            vec![Ok(SandboxTermination::Terminated)],
            Vec::new(),
        );
        let coordinator =
            CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());

        let error = coordinator
            .execute_one_shot(fixture.request)
            .await
            .unwrap_err();

        assert_eq!(
            error.code(),
            if already_applied {
                CoordinatorErrorCode::RecoveryRequired
            } else {
                CoordinatorErrorCode::StateConflict
            }
        );
        assert_eq!(
            runtime.calls(),
            [RuntimeCall::Prepare, RuntimeCall::Terminate]
        );
    }
}

#[tokio::test]
async fn activation_outcomes_are_terminal_only_after_cleanup() {
    for (activation, terminal, expected_code) in [
        (
            Ok(SandboxExecResult::new(7, Vec::new(), b"bad".to_vec(), false, 1024).unwrap()),
            ExecutionAuditState::Failed,
            None,
        ),
        (
            Err(zen_agent_domain::SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            )),
            ExecutionAuditState::Failed,
            Some(CoordinatorErrorCode::Runtime(
                SandboxErrorCode::BackendUnavailable,
            )),
        ),
        (
            Err(zen_agent_domain::SandboxRuntimeError::from_code(
                SandboxErrorCode::StartAmbiguous,
            )),
            ExecutionAuditState::StartAmbiguous,
            Some(CoordinatorErrorCode::Runtime(
                SandboxErrorCode::StartAmbiguous,
            )),
        ),
    ] {
        let fixture = fixture(CancellationToken::new());
        let terminal_record = if terminal == ExecutionAuditState::StartAmbiguous {
            fixture.ambiguous.clone()
        } else {
            fixture.failed.clone()
        };
        let mut advances = vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
        ];
        if activation.is_ok() {
            advances.push(Script::Value(AdvanceExecutionOutcome::Advanced(
                fixture.running.clone(),
            )));
        }
        advances.push(Script::Value(AdvanceExecutionOutcome::Advanced(
            terminal_record,
        )));
        let store = RecordingApprovalAuthorityStore::new(
            vec![Script::Value(admitted()), Script::Value(admitted())],
            vec![Script::Value(BeginExecutionIntentOutcome::Created(
                fixture.intent.clone(),
            ))],
            advances,
            Vec::new(),
        );
        let runtime = ScriptedSandboxRuntime::new(
            vec![Ok(fixture.lease)],
            vec![activation],
            vec![Ok(SandboxTermination::Terminated)],
            Vec::new(),
        );
        let coordinator =
            CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());

        let outcome = coordinator.execute_one_shot(fixture.request).await;

        match expected_code {
            Some(code) => assert_eq!(outcome.unwrap_err().code(), code),
            None => assert_eq!(
                outcome.unwrap().execution.state,
                ExecutionAuditState::Failed
            ),
        }
        assert_eq!(
            runtime.calls(),
            [
                RuntimeCall::Prepare,
                RuntimeCall::Activate,
                RuntimeCall::Terminate
            ]
        );
        assert_eq!(store.calls().last(), Some(&StoreCall::Advance(terminal)));
    }
}

#[tokio::test]
async fn cleanup_or_audit_uncertainty_blocks_the_shared_gate_and_opens_breaker() {
    for (termination, advances) in [
        (
            Err(zen_agent_domain::SandboxRuntimeError::from_code(
                SandboxErrorCode::TerminationFailed,
            )),
            vec![
                Script::Value(AdvanceExecutionOutcome::Advanced(
                    fixture(CancellationToken::new()).prepared,
                )),
                Script::Value(AdvanceExecutionOutcome::Advanced(
                    fixture(CancellationToken::new()).starting,
                )),
                Script::Value(AdvanceExecutionOutcome::Advanced(
                    fixture(CancellationToken::new()).running,
                )),
            ],
        ),
        (
            Ok(SandboxTermination::Terminated),
            vec![
                Script::Value(AdvanceExecutionOutcome::Advanced(
                    fixture(CancellationToken::new()).prepared,
                )),
                Script::Value(AdvanceExecutionOutcome::Advanced(
                    fixture(CancellationToken::new()).starting,
                )),
                Script::Value(AdvanceExecutionOutcome::Advanced(
                    fixture(CancellationToken::new()).running,
                )),
                Script::Fail("terminal audit failed"),
            ],
        ),
    ] {
        let fixture = fixture(CancellationToken::new());
        let gate = ready_gate();
        let store = RecordingApprovalAuthorityStore::new(
            vec![Script::Value(admitted()), Script::Value(admitted())],
            vec![Script::Value(BeginExecutionIntentOutcome::Created(
                fixture.intent.clone(),
            ))],
            advances,
            vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
                AuditBreakerHealth::Open,
                1,
            )))],
        );
        let runtime = ScriptedSandboxRuntime::new(
            vec![Ok(fixture.lease)],
            vec![Ok(SandboxExecResult::new(
                0,
                Vec::new(),
                Vec::new(),
                false,
                1024,
            )
            .unwrap())],
            vec![termination],
            vec![Ok(ReconcileOutcome::Running)],
        );
        let coordinator =
            CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate.clone());

        assert!(coordinator.execute_one_shot(fixture.request).await.is_err());
        assert!(!gate.effects_admitted());
        assert!(store.calls().contains(&StoreCall::OpenBreaker));
    }
}

#[tokio::test]
async fn unavailable_admission_or_intent_never_reaches_prepare() {
    for begin_failure in [false, true] {
        let fixture = fixture(CancellationToken::new());
        let store = RecordingApprovalAuthorityStore::new(
            if begin_failure {
                vec![Script::Value(admitted())]
            } else {
                vec![Script::Fail("admission unavailable")]
            },
            if begin_failure {
                vec![Script::Value(
                    BeginExecutionIntentOutcome::AuthorityUnavailable,
                )]
            } else {
                Vec::new()
            },
            Vec::new(),
            Vec::new(),
        );
        let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let coordinator =
            CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());

        let error = coordinator
            .execute_one_shot(fixture.request)
            .await
            .unwrap_err();

        assert!(matches!(
            error.code(),
            CoordinatorErrorCode::AuditUnavailable | CoordinatorErrorCode::AuthorityUnavailable
        ));
        assert!(runtime.calls().is_empty());
    }
}

#[tokio::test]
async fn prepared_audit_failure_cleans_and_sticks_shared_gate_even_if_breaker_write_fails() {
    let first_fixture = fixture(CancellationToken::new());
    let second_fixture = fixture(CancellationToken::new());
    let gate = ready_gate();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            first_fixture.intent.clone(),
        ))],
        vec![Script::Fail("prepared audit unavailable")],
        vec![Script::Fail("breaker persistence unavailable")],
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(first_fixture.lease)],
        Vec::new(),
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    );
    let first = CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate.clone());
    let second_coordinator =
        CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate.clone());

    assert!(first.execute_one_shot(first_fixture.request).await.is_err());
    let calls_after_first = store.calls();
    assert_eq!(
        runtime.calls(),
        [RuntimeCall::Prepare, RuntimeCall::Terminate]
    );
    assert!(calls_after_first.contains(&StoreCall::OpenBreaker));
    assert!(!gate.effects_admitted());

    assert_eq!(
        second_coordinator
            .execute_one_shot(second_fixture.request)
            .await
            .unwrap_err()
            .code(),
        CoordinatorErrorCode::RecoveryRequired
    );
    assert_eq!(store.calls(), calls_after_first);
}

#[tokio::test]
async fn running_audit_failure_still_terminates_then_blocks_and_opens_breaker() {
    let fixture = fixture(CancellationToken::new());
    let gate = ready_gate();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Fail("running audit unavailable"),
        ],
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(SandboxExecResult::new(
            0,
            Vec::new(),
            Vec::new(),
            false,
            1024,
        )
        .unwrap())],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    );
    let coordinator =
        CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate.clone());

    assert!(coordinator.execute_one_shot(fixture.request).await.is_err());

    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::Terminate
        ]
    );
    assert_eq!(store.calls().last(), Some(&StoreCall::OpenBreaker));
    assert!(!gate.effects_admitted());
}

#[tokio::test]
async fn cancellation_during_activation_drops_the_single_attempt_then_proves_absence() {
    let cancellation = CancellationToken::new();
    let fixture = fixture(cancellation.clone());
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.ambiguous.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(SandboxExecResult::new(
            0,
            Vec::new(),
            Vec::new(),
            false,
            1024,
        )
        .unwrap())],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_blocked_activation();
    let started = runtime.activate_started.notified();
    tokio::pin!(started);
    let coordinator =
        CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());
    let task = tokio::spawn(async move { coordinator.execute_one_shot(fixture.request).await });

    started.await;
    cancellation.cancel();
    let error = tokio::time::timeout(std::time::Duration::from_secs(1), task)
        .await
        .expect("activation cancellation did not return")
        .unwrap()
        .unwrap_err();

    assert_eq!(
        error.code(),
        CoordinatorErrorCode::Runtime(SandboxErrorCode::StartAmbiguous)
    );
    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::Terminate
        ]
    );
}

#[tokio::test]
async fn concurrent_duplicate_start_performs_exactly_one_activation() {
    let execution_id = zen_agent_domain::ExecutionIdentity::new();
    let first_fixture = fixture_with_execution(execution_id.clone(), CancellationToken::new());
    let second_fixture = fixture_with_execution(execution_id, CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
        ],
        vec![
            Script::Value(BeginExecutionIntentOutcome::Created(
                first_fixture.intent.clone(),
            )),
            Script::Value(BeginExecutionIntentOutcome::Duplicate(
                first_fixture.starting.clone(),
            )),
        ],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(
                first_fixture.prepared.clone(),
            )),
            Script::Value(AdvanceExecutionOutcome::Advanced(
                first_fixture.starting.clone(),
            )),
            Script::Value(AdvanceExecutionOutcome::Advanced(
                first_fixture.running.clone(),
            )),
            Script::Value(AdvanceExecutionOutcome::Advanced(
                first_fixture.succeeded.clone(),
            )),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(first_fixture.lease)],
        vec![Ok(SandboxExecResult::new(
            0,
            Vec::new(),
            Vec::new(),
            false,
            1024,
        )
        .unwrap())],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_blocked_activation();
    let started = runtime.activate_started.notified();
    tokio::pin!(started);
    let gate = ready_gate();
    let first = CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate.clone());
    let second = CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), gate);
    let first_task =
        tokio::spawn(async move { first.execute_one_shot(first_fixture.request).await });

    started.await;
    let duplicate = second
        .execute_one_shot(second_fixture.request)
        .await
        .unwrap_err();
    assert_eq!(duplicate.code(), CoordinatorErrorCode::RecoveryRequired);
    runtime.release_activate.notify_one();
    assert!(first_task.await.unwrap().is_ok());
    assert_eq!(
        runtime
            .calls()
            .into_iter()
            .filter(|call| *call == RuntimeCall::Activate)
            .count(),
        1
    );
}

#[test]
fn coordinator_debug_surfaces_redact_owner_and_output_bytes() {
    let fixture = fixture(CancellationToken::new());
    let request_debug = format!("{:?}", fixture.request);
    assert!(!request_debug.contains("abcdef0123456789abcdef0123456789"));
    assert!(!request_debug.contains("/usr/bin/bash"));
}

#[tokio::test]
async fn reconstructed_coordinator_with_real_sqlite_duplicate_start_never_activates() {
    use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteApprovalAuthorityStore};
    use zen_agent_domain::{
        ApprovalRequestLifecycle, ApprovalScope, BackendKind, ExecutionOrigin, RiskClass,
        ScopedApprovalRequestRecord, SessionId, TaskId,
    };
    use zen_agent_ports::{
        AdvanceExecutionCommand, ApprovalAuthorityStorePort, ApprovalDecision,
        BeginExecutionIntentCommand, CreateScopedApprovalOutcome, DecideScopedApprovalCommand,
        DecideScopedApprovalOutcome, ExecutionAuthority,
    };

    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("coordinator-duplicate.db");
    migrate_approval_authority_v0200(&database).await.unwrap();
    let store = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(
            &database,
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap(),
        )
        .await
        .unwrap(),
    );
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
                request_id: request_id.clone(),
                expected_updated_at: approval.updated_at,
                decision: ApprovalDecision::Approve,
                selected_scope: approval.requested_scope,
                actor: "operator-a".to_owned(),
                note: "approve once".to_owned(),
                ttl_policy: fixture.request.ttl_policy.clone(),
                now: now + time::Duration::seconds(1),
            })
            .await
            .unwrap(),
        DecideScopedApprovalOutcome::Resolved(_)
    ));
    let intent = match store
        .begin_execution_intent(BeginExecutionIntentCommand {
            trusted_actor: None,
            authority: fixture.request.authority.clone(),
            execution_id: fixture.request.plan.execution_id().clone(),
            effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
            execution_plan_digest: fixture.request.plan.execution_plan_digest().clone(),
            expected_grant_scope_digest: None,
            reusable_coverage: None,
            lease_nonce: fixture.request.lease_nonce.clone(),
            owner_token: fixture.request.owner_token.clone(),
            expected_breaker_epoch: 0,
            ttl_policy: fixture.request.ttl_policy.clone(),
            now: now + time::Duration::seconds(2),
        })
        .await
        .unwrap()
    {
        BeginExecutionIntentOutcome::Created(record) => record,
        other => panic!("intent not created: {other:?}"),
    };
    let prepared = match store
        .advance_execution(AdvanceExecutionCommand {
            execution_id: intent.execution_id.clone(),
            expected_state: intent.state,
            expected_revision: intent.state_revision,
            next_state: ExecutionAuditState::Prepared,
            prepared_evidence: Some(
                fixture
                    .lease
                    .prepared_evidence()
                    .persistence_record()
                    .unwrap(),
            ),
            reason_code: None,
            activation_admission_epoch: None,
            now: now + time::Duration::seconds(3),
        })
        .await
        .unwrap()
    {
        AdvanceExecutionOutcome::Advanced(record) => record,
        other => panic!("intent not prepared: {other:?}"),
    };
    assert!(matches!(
        store
            .advance_execution(AdvanceExecutionCommand {
                execution_id: prepared.execution_id.clone(),
                expected_state: prepared.state,
                expected_revision: prepared.state_revision,
                next_state: ExecutionAuditState::Starting,
                prepared_evidence: None,
                reason_code: None,
                activation_admission_epoch: Some(0),
                now: now + time::Duration::seconds(4),
            })
            .await
            .unwrap(),
        AdvanceExecutionOutcome::Advanced(_)
    ));

    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let reconstructed = CrashSafeExecutionCoordinator::new(store, runtime.clone(), ready_gate());
    let error = reconstructed
        .execute_one_shot(fixture.request)
        .await
        .unwrap_err();

    assert_eq!(error.code(), CoordinatorErrorCode::RecoveryRequired);
    assert!(runtime.calls().is_empty());
}
