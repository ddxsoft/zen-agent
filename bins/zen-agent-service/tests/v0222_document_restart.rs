#[path = "../../../crates/zen-agent-app/tests/support/document_service.rs"]
mod delivery;
use delivery::*;
use std::sync::Arc;
use zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore;
use zen_agent_domain::document_delivery::*;
use zen_agent_ports::document_delivery::*;
async fn crash_claim(f: &Fixture, exporting: bool) -> DocumentExportRecord {
    let input = DocumentEngineInput::new(
        uuid::Uuid::new_v4().to_string(),
        &zen_agent_app::document_delivery::projection::project_report(&f.ready).unwrap(),
        f.ready.frozen.sha256().into(),
        zen_agent_app::document_delivery::projection::report_projection_identity(),
        f.engine.identity().unwrap(),
        time::OffsetDateTime::now_utc(),
    )
    .unwrap();
    let r = match f
        .content
        .store
        .claim(&f.content.principal.owner, &f.ready, &command(), &input)
        .await
        .unwrap()
    {
        DocumentExportClaim::Created(r) => r,
        _ => panic!(),
    };
    if !exporting {
        return r;
    }
    f.content
        .store
        .transition(
            &r.owner,
            &r.export_id,
            r.record_revision,
            &DocumentExportUpdate {
                stage_result: None,
                phase: DocumentExportPhase::Exporting,
                execution_epoch: r.execution_epoch,
                cancel_requested: false,
                execution_blocked: true,
                approval: None,
                error_code: None,
            },
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn shutdown_uses_remaining_deadline_and_fences_a_worker_that_has_not_stopped() {
    use std::{sync::atomic::Ordering, time::Duration};
    let f = fixture(true, true, true, false, false).await;
    let a = f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .unwrap();
    f.started(1).await;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(100);
    tokio::time::sleep(Duration::from_millis(60)).await;
    let begin = tokio::time::Instant::now();
    assert!(!zen_agent_service::document_delivery::stop_documents(
        f.content.store.as_ref(),
        &f.content.principal.owner,
        &f.service,
        deadline
    )
    .await
    .unwrap());
    assert!(begin.elapsed() < Duration::from_millis(200));
    let r = f
        .service
        .get(&f.content.principal, &a.export_id)
        .await
        .unwrap();
    assert_eq!(r.phase, DocumentExportPhase::Interrupted);
    assert!(r.execution_blocked);
    assert_eq!(f.available_worker_slots(), 0);
    assert_eq!(
        f.service
            .download_pdf(&f.content.principal, &a.export_id)
            .await
            .unwrap_err()
            .status,
        409
    );
    assert_eq!(
        f.service
            .accept(&f.content.principal, &f.ready.output_id, command())
            .await
            .unwrap_err()
            .status,
        503
    );
    f.engine.release.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(60)).await;
    let after = f
        .service
        .get(&f.content.principal, &a.export_id)
        .await
        .unwrap();
    assert_eq!(after.phase, DocumentExportPhase::Interrupted);
    assert!(after.execution_blocked);
}
#[tokio::test]
async fn restart_keeps_ready_bytes_readable_when_disabled_and_never_replays_interrupted_work() {
    let f = fixture(true, false, false, false, false).await;
    let r = f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .unwrap();
    f.phase(&r.export_id, DocumentExportPhase::Ready).await;
    let before = f
        .service
        .download_pdf(&f.content.principal, &r.export_id)
        .await
        .unwrap();
    let preview = f
        .service
        .preview_page(&f.content.principal, &r.export_id, 1)
        .await
        .unwrap();
    let queued = crash_claim(&f, false).await;
    let running = crash_claim(&f, true).await;
    let baseline = f.model_calls();
    let starts = f.worker_starts();
    f.service.supervisor().request_stop();
    assert!(
        f.service
            .supervisor()
            .wait_idle(std::time::Duration::from_secs(1))
            .await
    );
    f.content.store.close().await;
    let store = Arc::new(
        SqliteAccessStore::connect(&f.content.contracts.directory.path().join("access.sqlite3"))
            .await
            .unwrap(),
    );
    assert!(
        zen_agent_service::document_delivery::recover(
            &store,
            &f.content.principal.owner,
            f.content.access.runtime()
        )
        .await
        .unwrap(),
        "uncertain actual execution remains blocked without original recovery proof"
    );
    let service = zen_agent_app::document_delivery::service::DocumentDeliveryService::from_access(
        &f.content.access,
        store.clone(),
        store.clone(),
        f.engine.clone(),
    )
    .with_enabled(false);
    assert_eq!(
        service
            .download_pdf(&f.content.principal, &r.export_id)
            .await
            .unwrap(),
        before
    );
    assert_eq!(
        service
            .preview_page(&f.content.principal, &r.export_id, 1)
            .await
            .unwrap(),
        preview
    );
    let q = store
        .get(&queued.owner, &queued.export_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(q.phase, DocumentExportPhase::Interrupted);
    assert!(!q.execution_blocked);
    assert_eq!(q.reserved_bytes, 0);
    let r = store
        .get(&running.owner, &running.export_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.phase, DocumentExportPhase::Interrupted);
    assert!(r.execution_blocked);
    assert_eq!(r.reserved_bytes, 16 * 1024 * 1024);
    assert_eq!(
        store
            .delete_terminal(&r.owner, &r.export_id)
            .await
            .unwrap_err()
            .status,
        409
    );
    assert_eq!(f.model_calls(), baseline);
    assert_eq!(f.worker_starts(), starts);
    store.close().await;
}
