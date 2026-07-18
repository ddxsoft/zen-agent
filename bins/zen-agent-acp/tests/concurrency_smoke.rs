use zen_agent_acp::{
    error::BridgeErrorKind,
    supervisor::{ConnectionPhase, ConnectionSupervisor},
    transport::TransportSignal,
};

#[tokio::test]
async fn admission_rejects_the_ninth_prompt_until_a_new_retry_after_release() {
    let supervisor = ConnectionSupervisor::new(8);
    let mut permits = Vec::new();
    for _ in 0..8 {
        permits.push(supervisor.try_admit_prompt().unwrap());
    }

    let rejected = supervisor.try_admit_prompt().unwrap_err();
    assert_eq!(rejected.kind(), BridgeErrorKind::ConnectionBusy);
    assert_eq!(rejected.public_code(), "acp.connection.turn_capacity");

    drop(permits.pop());
    let retry = supervisor.try_admit_prompt();
    assert!(
        retry.is_ok(),
        "only a new retry may use the released permit"
    );
}

#[tokio::test]
async fn task_failure_closes_admission_and_emits_one_signal() {
    let supervisor = ConnectionSupervisor::new(8);
    let mut signals = supervisor.subscribe();
    assert_eq!(supervisor.phase(), ConnectionPhase::Accepting);
    assert!(supervisor.fail_task());
    assert!(!supervisor.fail_task());
    assert_eq!(supervisor.phase(), ConnectionPhase::Closing);
    assert_eq!(signals.recv().await.unwrap(), TransportSignal::TaskFailed);
    assert!(
        signals.try_recv().is_err(),
        "failure signal must be idempotent"
    );

    let rejected = supervisor.try_admit_prompt().unwrap_err();
    assert_eq!(rejected.kind(), BridgeErrorKind::TransportClosed);
    assert_eq!(rejected.public_code(), "acp.connection.closing");
}
