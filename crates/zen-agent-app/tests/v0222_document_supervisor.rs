#[path = "support/document_service.rs"]
mod support;
use std::{sync::atomic::Ordering, time::Duration};
use support::*;
use zen_agent_domain::document_delivery::*;
#[tokio::test]
async fn disconnected_waiter_does_not_own_work_and_only_one_worker_runs() {
    let f = fixture(true, true, false, false, false).await;
    let (send, receive) = tokio::sync::oneshot::channel();
    let service = f.service.clone();
    let principal = f.content.principal.clone();
    let output = f.ready.output_id.clone();
    let waiter = tokio::spawn(async move {
        let a = service
            .accept(&principal, &output, command())
            .await
            .unwrap();
        send.send(a).unwrap();
        std::future::pending::<()>().await;
    });
    let a = receive.await.unwrap();
    waiter.abort();
    let _ = waiter.await;
    f.started(1).await;
    let b = f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(f.worker_starts(), 1);
    assert_eq!(f.available_worker_slots(), 0);
    f.engine.release.store(true, Ordering::SeqCst);
    f.phase(&a.export_id, DocumentExportPhase::Ready).await;
    f.phase(&b.export_id, DocumentExportPhase::Ready).await;
    assert!(
        f.service
            .supervisor()
            .wait_idle(Duration::from_secs(2))
            .await
    );
    assert_eq!(f.available_worker_slots(), 1);
}
#[tokio::test]
async fn cancellation_does_not_release_slot_until_actual_worker_ends() {
    let f = fixture(true, true, true, false, false).await;
    let a = f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .unwrap();
    f.started(1).await;
    let stopping = f
        .service
        .cancel(&f.content.principal, &a.export_id)
        .await
        .unwrap();
    assert!(stopping.cancel_requested);
    assert!(!stopping.phase.terminal());
    assert_eq!(f.available_worker_slots(), 0);
    assert!(
        !f.service
            .supervisor()
            .wait_idle(Duration::from_millis(70))
            .await
    );
    assert!(f
        .service
        .download_pdf(&f.content.principal, &a.export_id)
        .await
        .is_err());
    f.engine.release.store(true, Ordering::SeqCst);
    f.phase(&a.export_id, DocumentExportPhase::Cancelled).await;
    assert!(
        f.service
            .supervisor()
            .wait_idle(Duration::from_secs(2))
            .await
    );
    assert_eq!(f.available_worker_slots(), 1);
}
#[tokio::test]
async fn unproven_stop_retains_slot_and_shutdown_deadline() {
    let f = fixture(true, false, false, true, false).await;
    let a = f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .unwrap();
    let r = f
        .phase(&a.export_id, DocumentExportPhase::Interrupted)
        .await;
    assert!(r.execution_blocked);
    assert_eq!(f.available_worker_slots(), 0);
    f.service.supervisor().request_stop();
    assert!(
        !f.service
            .supervisor()
            .wait_idle(Duration::from_millis(80))
            .await
    );
    assert!(f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .is_err());
}
#[tokio::test]
async fn disabling_owner_racing_late_success_never_publishes() {
    let f = fixture(true, true, true, false, false).await;
    let a = f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .unwrap();
    f.started(1).await;
    f.content.enabled.store(false, Ordering::SeqCst);
    f.engine.release.store(true, Ordering::SeqCst);
    assert!(
        f.service
            .supervisor()
            .wait_idle(Duration::from_secs(2))
            .await
    );
    f.content.enabled.store(true, Ordering::SeqCst);
    let r = f
        .service
        .get(&f.content.principal, &a.export_id)
        .await
        .unwrap();
    assert_ne!(r.phase, DocumentExportPhase::Ready);
    assert!(f
        .service
        .download_pdf(&f.content.principal, &a.export_id)
        .await
        .is_err());
}

#[tokio::test]
async fn four_waiting_exports_count_as_active_without_holding_worker_and_late_approval_cannot_run_cancelled(
) {
    let f = fixture(false, false, false, false, false).await;
    let mut ids = Vec::new();
    for _ in 0..4 {
        let a = f
            .service
            .accept(&f.content.principal, &f.ready.output_id, command())
            .await
            .unwrap();
        f.phase(&a.export_id, DocumentExportPhase::AwaitingApproval)
            .await;
        ids.push(a.export_id);
    }
    assert_eq!(
        f.service
            .accept(&f.content.principal, &f.ready.output_id, command())
            .await
            .unwrap_err()
            .code,
        "export_quota_exceeded"
    );
    assert_eq!(f.available_worker_slots(), 1);
    assert_eq!(f.worker_starts(), 0);
    for id in &ids {
        f.service.cancel(&f.content.principal, id).await.unwrap();
    }
    f.engine.approved.store(true, Ordering::SeqCst);
    for id in &ids {
        f.phase(id, DocumentExportPhase::Cancelled).await;
    }
    assert!(
        f.service
            .supervisor()
            .wait_idle(Duration::from_secs(2))
            .await
    );
    assert_eq!(f.worker_starts(), 0);
}
