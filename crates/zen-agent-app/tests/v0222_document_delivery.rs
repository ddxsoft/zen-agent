#[path = "support/document_service.rs"]
mod support;
use std::sync::atomic::Ordering;
use support::*;
use zen_agent_domain::{document_delivery::*, mobile_access::*};
#[tokio::test]
async fn concurrent_same_intent_replays_without_new_generation_or_worker() {
    let f = fixture(true, false, false, false, false).await;
    let c = command();
    let baseline = f.model_calls();
    let (a, b) = tokio::join!(
        f.service
            .accept(&f.content.principal, &f.ready.output_id, c.clone()),
        f.service
            .accept(&f.content.principal, &f.ready.output_id, c.clone())
    );
    let a = a.unwrap();
    assert_eq!(a.export_id, b.unwrap().export_id);
    f.phase(&a.export_id, DocumentExportPhase::Ready).await;
    f.engine.missing.store(true, Ordering::SeqCst);
    assert_eq!(
        f.service
            .accept(&f.content.principal, &f.ready.output_id, c)
            .await
            .unwrap()
            .export_id,
        a.export_id
    );
    assert_eq!(f.model_calls(), baseline);
    assert_eq!(f.web_calls(), 0);
    assert_eq!(f.worker_starts(), 1);
    assert!(f
        .service
        .download_pdf(&f.content.principal, &a.export_id)
        .await
        .unwrap()
        .starts_with(b"%PDF-"));
}
#[tokio::test]
async fn owner_isolation_non_ready_download_and_explicit_delete() {
    let f = fixture(false, false, false, false, false).await;
    let a = f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .unwrap();
    f.phase(&a.export_id, DocumentExportPhase::AwaitingApproval)
        .await;
    assert_eq!(
        f.service
            .download_pdf(&f.content.principal, &a.export_id)
            .await
            .unwrap_err()
            .status,
        409
    );
    let mut other = f.content.principal.clone();
    other.owner = OwnerKey::new("https://issuer.test", "other", "instance").unwrap();
    assert_eq!(
        f.service
            .get(&other, &a.export_id)
            .await
            .unwrap_err()
            .status,
        404
    );
    assert_eq!(
        f.service
            .delete(&f.content.principal, &a.export_id)
            .await
            .unwrap_err()
            .status,
        409
    );
    f.service
        .cancel(&f.content.principal, &a.export_id)
        .await
        .unwrap();
    f.phase(&a.export_id, DocumentExportPhase::Cancelled).await;
    f.service
        .delete(&f.content.principal, &a.export_id)
        .await
        .unwrap();
    assert_eq!(
        f.service
            .get(&f.content.principal, &a.export_id)
            .await
            .unwrap_err()
            .status,
        404
    );
    assert_eq!(f.worker_starts(), 0);
}
#[tokio::test]
async fn preview_failure_retains_pdf_success_without_publishing_or_changing_content() {
    let f = fixture(true, false, false, false, true).await;
    let a = f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .unwrap();
    let failed = f.phase(&a.export_id, DocumentExportPhase::Failed).await;
    assert_eq!(failed.export_status, DocumentStageStatus::Succeeded);
    assert_eq!(failed.render_status, DocumentStageStatus::Failed);
    assert!(f
        .service
        .download_pdf(&f.content.principal, &a.export_id)
        .await
        .is_err());
    use zen_agent_ports::mobile_outputs::OutputStorePort;
    assert_eq!(
        f.content
            .store
            .get_output(&f.content.principal.owner, &f.ready.output_id)
            .await
            .unwrap()
            .unwrap()
            .phase,
        OutputPhase::Ready
    );
}

#[tokio::test]
async fn failed_ready_transaction_does_not_publish_bytes_or_change_parent() {
    let f = fixture(true, true, false, false, false).await;
    let a = f
        .service
        .accept(&f.content.principal, &f.ready.output_id, command())
        .await
        .unwrap();
    f.started(1).await;
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        f.content
            .contracts
            .directory
            .path()
            .join("access.sqlite3")
            .to_string_lossy()
            .replace('\\', "/")
    ))
    .await
    .unwrap();
    use sqlx::Executor;
    pool.execute("CREATE TRIGGER fail_document_ready BEFORE UPDATE ON document_exports WHEN NEW.phase='ready' BEGIN SELECT RAISE(ABORT,'full'); END").await.unwrap();
    f.engine.release.store(true, Ordering::SeqCst);
    f.phase(&a.export_id, DocumentExportPhase::Failed).await;
    assert!(f
        .service
        .download_pdf(&f.content.principal, &a.export_id)
        .await
        .is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM document_export_blobs")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    use zen_agent_ports::mobile_outputs::OutputStorePort;
    let parent = f
        .content
        .store
        .get_output(&f.content.principal.owner, &f.ready.output_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&parent).unwrap(),
        serde_json::to_value(&f.ready).unwrap()
    );
    pool.close().await;
}
