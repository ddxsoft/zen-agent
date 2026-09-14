use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    BoundedStdioExchange, BoundedStdioReply, ExecutionAuditState, SandboxTermination,
};
use zen_agent_ports::{AdvanceExecutionOutcome, BeginExecutionIntentOutcome};

use super::super::{CrashSafeExecutionCoordinator, EffectAdmissionGate, ProcessSessionDisposition};
use super::support::{
    admitted, process_fixture, RecordingApprovalAuthorityStore, RuntimeCall, Script,
    ScriptedSandboxRuntime, StoreCall,
};

fn ready_gate() -> Arc<EffectAdmissionGate> {
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    gate
}

#[tokio::test]
async fn process_session_starts_once_exchanges_twice_and_terminates_idempotently() {
    let fixture = process_fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
        ],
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
        Vec::new(),
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_process_session(vec![
        Ok(BoundedStdioReply::new(b"one".to_vec(), false, 1024).unwrap()),
        Ok(BoundedStdioReply::new(b"two".to_vec(), false, 1024).unwrap()),
    ]);
    let coordinator =
        CrashSafeExecutionCoordinator::new(store.clone(), runtime.clone(), ready_gate());

    let mut session = coordinator
        .start_process_session(fixture.request)
        .await
        .unwrap();
    assert_eq!(session.execution_state(), ExecutionAuditState::Running);
    for expected in [b"one".as_slice(), b"two".as_slice()] {
        let reply = coordinator
            .exchange_process_session(
                &session,
                BoundedStdioExchange::new(Vec::new(), 100, 1024).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reply.payload(), expected);
    }
    let first = coordinator
        .terminate_process_session(&mut session, ProcessSessionDisposition::Succeeded)
        .await
        .unwrap();
    let second = coordinator
        .terminate_process_session(&mut session, ProcessSessionDisposition::Succeeded)
        .await
        .unwrap();

    assert_eq!(first.state, ExecutionAuditState::Succeeded);
    assert_eq!(second.state_revision, first.state_revision);
    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::Exchange,
            RuntimeCall::Exchange,
            RuntimeCall::Terminate,
        ]
    );
    assert_eq!(
        store
            .calls()
            .iter()
            .filter(|call| **call == StoreCall::Begin)
            .count(),
        1
    );
    assert_eq!(
        runtime
            .calls()
            .iter()
            .filter(|call| **call == RuntimeCall::Activate)
            .count(),
        1
    );
}

#[tokio::test]
async fn duplicate_or_already_applied_start_never_activates_process_session() {
    for duplicate in [true, false] {
        let fixture = process_fixture(CancellationToken::new());
        let store = RecordingApprovalAuthorityStore::new(
            if duplicate {
                vec![Script::Value(admitted())]
            } else {
                vec![Script::Value(admitted()), Script::Value(admitted())]
            },
            vec![Script::Value(if duplicate {
                BeginExecutionIntentOutcome::Duplicate(fixture.starting.clone())
            } else {
                BeginExecutionIntentOutcome::Created(fixture.intent.clone())
            })],
            if duplicate {
                Vec::new()
            } else {
                vec![
                    Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
                    Script::Value(AdvanceExecutionOutcome::AlreadyApplied(
                        fixture.starting.clone(),
                    )),
                ]
            },
            Vec::new(),
        );
        let runtime = ScriptedSandboxRuntime::new(
            if duplicate {
                Vec::new()
            } else {
                vec![Ok(fixture.lease)]
            },
            Vec::new(),
            if duplicate {
                Vec::new()
            } else {
                vec![Ok(SandboxTermination::Terminated)]
            },
            Vec::new(),
        )
        .with_process_session(Vec::new());
        let coordinator = CrashSafeExecutionCoordinator::new(store, runtime.clone(), ready_gate());

        assert!(coordinator
            .start_process_session(fixture.request)
            .await
            .is_err());
        assert!(!runtime.calls().contains(&RuntimeCall::Activate));
    }
}

#[tokio::test]
async fn oversized_exchange_is_rejected_before_runtime_and_keeps_running() {
    let fixture = process_fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
        ],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
        ],
        Vec::new(),
    );
    let runtime =
        ScriptedSandboxRuntime::new(vec![Ok(fixture.lease)], Vec::new(), Vec::new(), Vec::new())
            .with_process_session(Vec::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime.clone(), ready_gate());
    let session = coordinator
        .start_process_session(fixture.request)
        .await
        .unwrap();

    assert!(coordinator
        .exchange_process_session(
            &session,
            BoundedStdioExchange::new(Vec::new(), 100, 65_537).unwrap(),
        )
        .await
        .is_err());
    assert_eq!(session.execution_state(), ExecutionAuditState::Running);
    assert!(!runtime.calls().contains(&RuntimeCall::Exchange));
}

#[tokio::test]
async fn expired_or_failed_exchange_leaves_session_running_for_explicit_termination() {
    let fixture = process_fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
        ],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
        ],
        Vec::new(),
    );
    let runtime =
        ScriptedSandboxRuntime::new(vec![Ok(fixture.lease)], Vec::new(), Vec::new(), Vec::new())
            .with_process_session(vec![Err(zen_agent_domain::SandboxRuntimeError::from_code(
                zen_agent_domain::SandboxErrorCode::SessionExpired,
            ))]);
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime.clone(), ready_gate());
    let mut session = coordinator
        .start_process_session(fixture.request)
        .await
        .unwrap();

    assert!(coordinator
        .exchange_process_session(
            &session,
            BoundedStdioExchange::new(Vec::new(), 100, 1024).unwrap(),
        )
        .await
        .is_err());
    assert_eq!(session.execution_state(), ExecutionAuditState::Running);
    session.handle = zen_agent_domain::ProcessSessionHandle::from_running_lease(
        zen_agent_domain::ProcessSessionId::new(),
        &session.lease,
        "expired-session".to_owned(),
        time::OffsetDateTime::now_utc() - time::Duration::seconds(61),
        1_048_576,
        65_536,
    )
    .unwrap();
    let exchanges_before = runtime
        .calls()
        .iter()
        .filter(|call| **call == RuntimeCall::Exchange)
        .count();
    assert!(coordinator
        .exchange_process_session(
            &session,
            BoundedStdioExchange::new(Vec::new(), 100, 1024).unwrap(),
        )
        .await
        .is_err());
    assert_eq!(
        runtime
            .calls()
            .iter()
            .filter(|call| **call == RuntimeCall::Exchange)
            .count(),
        exchanges_before
    );
}

#[tokio::test]
async fn cancellation_during_session_prepare_is_awaited_cleaned_and_aborted() {
    let cancellation = CancellationToken::new();
    let fixture = process_fixture(cancellation.clone());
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
    .with_blocked_prepare()
    .with_process_session(Vec::new());
    let started = runtime.prepare_started.notified();
    tokio::pin!(started);
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime.clone(), ready_gate());
    let task =
        tokio::spawn(async move { coordinator.start_process_session(fixture.request).await });

    started.await;
    cancellation.cancel();
    runtime.release_prepare.notify_one();
    assert!(task.await.unwrap().is_err());
    assert_eq!(
        runtime.calls(),
        [RuntimeCall::Prepare, RuntimeCall::Terminate]
    );
}

#[tokio::test]
async fn process_session_terminal_audit_failure_blocks_gate_and_opens_breaker() {
    let fixture = process_fixture(CancellationToken::new());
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
            Script::Fail("terminal audit failed"),
        ],
        vec![Script::Value(
            zen_agent_ports::BreakerMutationOutcome::Updated(super::support::snapshot(
                zen_agent_domain::AuditBreakerHealth::Open,
                1,
            )),
        )],
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        Vec::new(),
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_process_session(Vec::new());
    let coordinator = CrashSafeExecutionCoordinator::new(store.clone(), runtime, gate.clone());
    let mut session = coordinator
        .start_process_session(fixture.request)
        .await
        .unwrap();

    assert!(coordinator
        .terminate_process_session(&mut session, ProcessSessionDisposition::Failed)
        .await
        .is_err());
    assert!(!gate.effects_admitted());
    assert_eq!(store.calls().last(), Some(&StoreCall::OpenBreaker));
}
