#[allow(dead_code)]
#[path = "support/document_bundle.rs"]
mod support;
use sqlx::{Executor, SqlitePool};
use uuid::Uuid;
use zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore;
use zen_agent_domain::{document_delivery::*, mobile_access::*};
use zen_agent_ports::{
    document_delivery::DocumentExportStorePort, mobile_access::AccessStorePort,
    mobile_outputs::OutputStorePort,
};

fn original() -> OutputRecord {
    OutputRecord::from_storage(
        serde_json::from_str(include_str!(
            "../../zen-agent-app/tests/fixtures/document_delivery/ready-output.json"
        ))
        .unwrap(),
    )
    .unwrap()
}
fn command() -> DocumentExportCommand {
    DocumentExportCommand {
        client_export_id: Uuid::new_v4().to_string(),
        format: "pdf".into(),
        layout_id: "report-a4-v1".into(),
    }
}
fn identity() -> DocumentEngineIdentity {
    DocumentEngineIdentity {
        image_digest: format!("sha256:{}", "a".repeat(64)),
        worker_sha256: "b".repeat(64),
        template_sha256: "c".repeat(64),
        font_regular_sha256: "d".repeat(64),
        font_bold_sha256: "e".repeat(64),
        typst_version: "0.15.1".into(),
        poppler_version: "26.07.0".into(),
    }
}
fn input(output: &OutputRecord) -> DocumentEngineInput {
    let projection = serde_json::from_value(
        output.document.as_ref().unwrap()["provenance"]["report_projection"].clone(),
    )
    .unwrap();
    let report = ValidatedReport::from_ready_output(output, &projection).unwrap();
    DocumentEngineInput::new(
        Uuid::new_v4().to_string(),
        &report,
        output.frozen.sha256().into(),
        projection,
        identity(),
        time::OffsetDateTime::now_utc(),
    )
    .unwrap()
}
fn claimed(c: DocumentExportClaim) -> DocumentExportRecord {
    match c {
        DocumentExportClaim::Created(r) | DocumentExportClaim::Replay(r) => r,
    }
}
fn update(r: &DocumentExportRecord, phase: DocumentExportPhase) -> DocumentExportUpdate {
    DocumentExportUpdate {
        stage_result: None,
        phase,
        execution_epoch: r.execution_epoch,
        cancel_requested: r.cancel_requested,
        execution_blocked: matches!(
            phase,
            DocumentExportPhase::Exporting | DocumentExportPhase::Rendering
        ),
        approval: None,
        error_code: None,
    }
}
async fn setup() -> (tempfile::TempDir, SqliteAccessStore, OutputRecord) {
    let directory = tempfile::tempdir().unwrap();
    let store = SqliteAccessStore::connect(&directory.path().join("access.sqlite3"))
        .await
        .unwrap();
    let source = original();
    let session = Uuid::new_v4().to_string();
    store
        .bind_session(&source.owner, &session, None)
        .await
        .unwrap();
    let r = match store
        .claim_output(
            &source.owner,
            &session,
            &source.command,
            &source.frozen,
            &source.preset_digest,
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap()
    {
        OutputClaim::Created(r) => r,
        _ => panic!(),
    };
    let r = store
        .cas_output(
            &r.owner,
            &r.output_id,
            r.record_revision,
            &OutputUpdate::phase(OutputPhase::Generating),
        )
        .await
        .unwrap();
    let mut u = OutputUpdate::phase(OutputPhase::Validating);
    u.generation_result = source.generation_result.clone();
    let r = store
        .cas_output(&r.owner, &r.output_id, r.record_revision, &u)
        .await
        .unwrap();
    let validated = ValidatedOutput::new(
        &source.frozen,
        source.generation_result.unwrap(),
        source.validation_result.unwrap(),
        source.document.unwrap(),
    )
    .unwrap();
    let ready = OutputStorePort::commit_ready(
        &store,
        &r.owner,
        &r.output_id,
        r.record_revision,
        &validated,
    )
    .await
    .unwrap();
    (directory, store, ready)
}
async fn pool(d: &tempfile::TempDir) -> SqlitePool {
    SqlitePool::connect(&format!(
        "sqlite://{}",
        d.path().join("access.sqlite3").display()
    ))
    .await
    .unwrap()
}
async fn reserve(s: &SqliteAccessStore, output: &OutputRecord) -> DocumentExportRecord {
    claimed(
        s.claim(&output.owner, output, &command(), &input(output))
            .await
            .unwrap(),
    )
}
async fn rendering(s: &SqliteAccessStore, output: &OutputRecord) -> DocumentExportRecord {
    let r = reserve(s, output).await;
    let r = s
        .transition(
            &r.owner,
            &r.export_id,
            r.record_revision,
            &update(&r, DocumentExportPhase::Exporting),
        )
        .await
        .unwrap();
    s.transition(
        &r.owner,
        &r.export_id,
        r.record_revision,
        &update(&r, DocumentExportPhase::Rendering),
    )
    .await
    .unwrap()
}
fn bundle(r: &DocumentExportRecord) -> DocumentBundle {
    support::bundle(&r.input)
}

#[tokio::test]
async fn stage_facts_require_terminal_update_and_cannot_regress_verified_pdf() {
    let (_d, s, o) = setup().await;
    let r = rendering(&s, &o).await;
    let mut non_terminal = update(&r, DocumentExportPhase::Rendering);
    non_terminal.stage_result = Some((
        DocumentStageStatus::Succeeded,
        DocumentStageStatus::Succeeded,
    ));
    assert!(s
        .transition(&o.owner, &r.export_id, r.record_revision, &non_terminal)
        .await
        .is_err());
    let mut regression = update(&r, DocumentExportPhase::Failed);
    regression.stage_result = Some((DocumentStageStatus::Failed, DocumentStageStatus::Pending));
    assert!(s
        .transition(&o.owner, &r.export_id, r.record_revision, &regression)
        .await
        .is_err());
    let mut failure = update(&r, DocumentExportPhase::Failed);
    failure.stage_result = Some((DocumentStageStatus::Succeeded, DocumentStageStatus::Failed));
    let failed = s
        .transition(&o.owner, &r.export_id, r.record_revision, &failure)
        .await
        .unwrap();
    assert_eq!(failed.export_status, DocumentStageStatus::Succeeded);
    assert_eq!(failed.render_status, DocumentStageStatus::Failed);
    assert!(s
        .blob(&o.owner, &r.export_id, DocumentBlobKind::Pdf, 0)
        .await
        .is_err());
}

#[tokio::test]
async fn schema_zero_one_two_upgrade_three_reopens_and_future_refuses() {
    for version in 0..=4 {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("access.sqlite3");
        std::fs::File::create(&path).unwrap();
        let p = pool(&directory).await;
        if version >= 1 {
            p.execute(include_str!(
                "../src/mobile_access/migrations/0001_access.sql"
            ))
            .await
            .unwrap();
        }
        if version >= 2 {
            p.execute(include_str!(
                "../src/mobile_access/migrations/0002_outputs.sql"
            ))
            .await
            .unwrap();
        }
        if version >= 3 {
            p.close().await;
            let s = SqliteAccessStore::connect(&path).await.unwrap();
            s.close().await;
            let p = pool(&directory).await;
            if version == 4 {
                p.execute("PRAGMA user_version=4").await.unwrap();
            }
            p.close().await;
        } else {
            p.close().await;
        }
        let result = SqliteAccessStore::connect(&path).await;
        if version == 4 {
            assert_eq!(result.err().unwrap().code, "unsupported_access_schema");
        } else {
            result.unwrap().close().await;
            let p = pool(&directory).await;
            assert_eq!(
                sqlx::query_scalar::<_, i64>("PRAGMA user_version")
                    .fetch_one(&p)
                    .await
                    .unwrap(),
                3
            );
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM document_exports")
                    .fetch_one(&p)
                    .await
                    .unwrap(),
                0
            );
            p.close().await;
        }
    }
}
#[tokio::test]
async fn failed_migration_rolls_back_ddl_and_version() {
    let d = tempfile::tempdir().unwrap();
    std::fs::File::create(d.path().join("access.sqlite3")).unwrap();
    let p = pool(&d).await;
    p.execute(include_str!(
        "../src/mobile_access/migrations/0001_access.sql"
    ))
    .await
    .unwrap();
    p.execute(include_str!(
        "../src/mobile_access/migrations/0002_outputs.sql"
    ))
    .await
    .unwrap();
    p.execute("CREATE TABLE document_export_blobs(broken INTEGER)")
        .await
        .unwrap();
    assert!(SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&p)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM sqlite_master WHERE name='document_exports'"
        )
        .fetch_one(&p)
        .await
        .unwrap(),
        0
    );
    p.close().await;
}
#[tokio::test]
async fn concurrent_same_key_claims_one_snapshot_and_changed_parent_conflicts() {
    let (_d, s, o) = setup().await;
    let c = command();
    let a = input(&o);
    let mut b = input(&o);
    b.engine.worker_sha256 = "f".repeat(64);
    let (left, right) = tokio::join!(s.claim(&o.owner, &o, &c, &a), s.claim(&o.owner, &o, &c, &b));
    let left = left.unwrap();
    let right = right.unwrap();
    assert_eq!(
        usize::from(matches!(left, DocumentExportClaim::Created(_)))
            + usize::from(matches!(right, DocumentExportClaim::Created(_))),
        1
    );
    let left = claimed(left);
    let right = claimed(right);
    assert_eq!(left.export_id, right.export_id);
    assert_eq!(left.execution_input_digest, right.execution_input_digest);
    let mut other = o.clone();
    other.output_id = Uuid::new_v4().to_string();
    assert_eq!(
        s.claim(&o.owner, &other, &c, &a).await.unwrap_err().status,
        409
    );
}
#[tokio::test]
async fn other_owner_and_unstored_or_non_ready_parent_never_get_a_claim() {
    let (_d, s, o) = setup().await;
    let other = OwnerKey::new("issuer", "b", "instance").unwrap();
    assert_eq!(
        s.claim(&other, &o, &command(), &input(&o))
            .await
            .unwrap_err()
            .status,
        404
    );
    let r = reserve(&s, &o).await;
    assert!(s.get(&other, &r.export_id).await.unwrap().is_none());
    assert_eq!(
        s.blob(&other, &r.export_id, DocumentBlobKind::Pdf, 0)
            .await
            .unwrap_err()
            .status,
        404
    );
    assert_eq!(
        s.delete_terminal(&other, &r.export_id)
            .await
            .unwrap_err()
            .status,
        404
    );
    let mut changed = o.clone();
    changed.phase = OutputPhase::Validating;
    assert!(s
        .claim(&o.owner, &changed, &command(), &input(&o))
        .await
        .is_err());
}
#[tokio::test]
async fn concurrent_active_claims_never_exceed_four_and_terminal_delete_is_explicit() {
    let (d, s, o) = setup().await;
    let commands = (0..8).map(|_| command()).collect::<Vec<_>>();
    let inputs = (0..8).map(|_| input(&o)).collect::<Vec<_>>();
    let mut tasks = tokio::task::JoinSet::new();
    for (c, i) in commands.into_iter().zip(inputs) {
        let s = s.clone();
        let o = o.clone();
        tasks.spawn(async move { s.claim(&o.owner, &o, &c, &i).await });
    }
    let mut result = Vec::new();
    while let Some(r) = tasks.join_next().await {
        result.push(r.unwrap());
    }
    assert_eq!(result.iter().filter(|r| r.is_ok()).count(), 4);
    for error in result.iter().filter_map(|r| r.as_ref().err()) {
        assert_eq!(error.code, "export_quota_exceeded");
    }
    let p = pool(&d).await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT sum(reserved_bytes) FROM document_exports")
            .fetch_one(&p)
            .await
            .unwrap(),
        4 * 16 * 1024 * 1024
    );
    let r = s
        .list(&o.owner, &o.output_id, &PageQuery::default())
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(
        s.delete_terminal(&o.owner, &r.export_id)
            .await
            .unwrap_err()
            .status,
        409
    );
    p.close().await;
}
#[tokio::test]
async fn ready_commit_and_bytes_are_atomic_owned_immutable_and_survive_reopen() {
    let (d, s, o) = setup().await;
    let r = rendering(&s, &o).await;
    let b = bundle(&r);
    let ready =
        DocumentExportStorePort::commit_ready(&s, &o.owner, &r.export_id, r.record_revision, &b)
            .await
            .unwrap();
    assert_eq!(ready.phase, DocumentExportPhase::Ready);
    assert_eq!(ready.reserved_bytes, 0);
    assert_eq!(
        s.blob(&o.owner, &r.export_id, DocumentBlobKind::Pdf, 0)
            .await
            .unwrap(),
        *b.pdf()
    );
    assert!(s
        .transition(
            &o.owner,
            &r.export_id,
            ready.record_revision,
            &update(&ready, DocumentExportPhase::Queued)
        )
        .await
        .is_err());
    s.close().await;
    let s = SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .unwrap();
    assert_eq!(
        s.blob(&o.owner, &r.export_id, DocumentBlobKind::PagePng, 1)
            .await
            .unwrap(),
        b.pages()[0]
    );
    assert_eq!(s.reconcile(&o.owner).await.unwrap(), 0);
    s.delete_terminal(&o.owner, &r.export_id).await.unwrap();
    assert!(s.get(&o.owner, &r.export_id).await.unwrap().is_none());
    assert!(s
        .get_output(&o.owner, &o.output_id)
        .await
        .unwrap()
        .is_some());
}
#[tokio::test]
async fn cancellation_bad_digest_and_commit_failure_cannot_publish_blobs() {
    let (d, s, o) = setup().await;
    let r = rendering(&s, &o).await;
    let b = bundle(&r);
    let mut unrelated = r.input.clone();
    unrelated.export_id = Uuid::new_v4().to_string();
    let bad = support::bundle(&unrelated);
    assert!(DocumentExportStorePort::commit_ready(
        &s,
        &o.owner,
        &r.export_id,
        r.record_revision,
        &bad
    )
    .await
    .is_err());
    let p = pool(&d).await;
    p.execute("CREATE TRIGGER fail_document_ready BEFORE UPDATE ON document_exports WHEN NEW.phase='ready' BEGIN SELECT RAISE(ABORT,'full'); END").await.unwrap();
    assert!(DocumentExportStorePort::commit_ready(
        &s,
        &o.owner,
        &r.export_id,
        r.record_revision,
        &b
    )
    .await
    .is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM document_export_blobs")
            .fetch_one(&p)
            .await
            .unwrap(),
        0
    );
    p.execute("DROP TRIGGER fail_document_ready").await.unwrap();
    let mut u = update(&r, r.phase);
    u.cancel_requested = true;
    u.execution_blocked = true;
    let cancelled = s
        .transition(&o.owner, &r.export_id, r.record_revision, &u)
        .await
        .unwrap();
    assert!(DocumentExportStorePort::commit_ready(
        &s,
        &o.owner,
        &r.export_id,
        cancelled.record_revision,
        &b
    )
    .await
    .is_err());
    assert_eq!(
        s.blob(&o.owner, &r.export_id, DocumentBlobKind::Pdf, 0)
            .await
            .unwrap_err()
            .status,
        404
    );
    p.close().await;
}

#[tokio::test]
async fn retention_limit_and_logical_blob_reservations_are_transactional() {
    let (d, s, o) = setup().await;
    let p = pool(&d).await;
    for n in 0..32 {
        let r = reserve(&s, &o).await;
        let done = s
            .transition(
                &o.owner,
                &r.export_id,
                r.record_revision,
                &update(&r, DocumentExportPhase::Failed),
            )
            .await
            .unwrap();
        assert_eq!(done.reserved_bytes, 0);
        if n < 15 {
            sqlx::query("INSERT INTO document_export_blobs(export_id,kind,page_no,sha256,bytes) VALUES(?,'pdf',0,?,zeroblob(8388608))").bind(&r.export_id).bind("a".repeat(64)).execute(&p).await.unwrap();
            for page in 1..=8 {
                sqlx::query("INSERT INTO document_export_blobs(export_id,kind,page_no,sha256,bytes) VALUES(?,'page_png',?,?,zeroblob(1048576))").bind(&r.export_id).bind(page).bind("b".repeat(64)).execute(&p).await.unwrap();
            }
        }
    }
    assert_eq!(
        s.claim(&o.owner, &o, &command(), &input(&o))
            .await
            .unwrap_err()
            .code,
        "export_quota_exceeded"
    );
    let page = s
        .list(
            &o.owner,
            &o.output_id,
            &PageQuery::new(50, None, None).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(page.items.len(), 32);
    for r in page.items.iter().take(2) {
        s.delete_terminal(&o.owner, &r.export_id).await.unwrap();
    }
    let a = command();
    let b = command();
    let ia = input(&o);
    let ib = input(&o);
    let (a, b) = tokio::join!(
        s.claim(&o.owner, &o, &a, &ia),
        s.claim(&o.owner, &o, &b, &ib)
    );
    assert_eq!(
        usize::from(a.is_ok()) + usize::from(b.is_ok()),
        1,
        "240MiB blobs leave only one 16MiB reservation"
    );
    p.close().await;
}

#[tokio::test]
async fn approval_is_pinned_and_recovery_does_not_requeue_or_clear_uncertainty() {
    let (d, s, o) = setup().await;
    let r = reserve(&s, &o).await;
    let approval = DocumentApproval {
        request_id: Uuid::new_v4().to_string(),
        plan_digest: "a".repeat(64),
        expires_at: r.created_at + time::Duration::minutes(15),
    };
    let mut u = update(&r, DocumentExportPhase::AwaitingApproval);
    u.approval = Some(approval.clone());
    let r = s
        .transition(&o.owner, &r.export_id, r.record_revision, &u)
        .await
        .unwrap();
    let mut changed = update(&r, r.phase);
    let mut different = approval;
    different.expires_at += time::Duration::minutes(1);
    changed.approval = Some(different);
    assert!(s
        .transition(&o.owner, &r.export_id, r.record_revision, &changed)
        .await
        .is_err());
    let r = s
        .transition(
            &o.owner,
            &r.export_id,
            r.record_revision,
            &update(&r, DocumentExportPhase::Exporting),
        )
        .await
        .unwrap();
    s.close().await;
    let s = SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .unwrap();
    assert_eq!(s.reconcile(&o.owner).await.unwrap(), 1);
    let interrupted = s.get(&o.owner, &r.export_id).await.unwrap().unwrap();
    assert_eq!(interrupted.phase, DocumentExportPhase::Interrupted);
    assert!(interrupted.execution_blocked);
    assert_eq!(interrupted.reserved_bytes, DOCUMENT_BUNDLE_MAX);
    assert_eq!(
        s.delete_terminal(&o.owner, &r.export_id)
            .await
            .unwrap_err()
            .status,
        409
    );
    assert_eq!(s.reconcile(&o.owner).await.unwrap(), 0);
}

#[tokio::test]
async fn cleanup_visits_only_expired_unpublished_blobs_at_most_sixteen_per_minute() {
    use std::sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    };
    let (d, s, o) = setup().await;
    let p = pool(&d).await;
    for n in 0..24 {
        let r = reserve(&s, &o).await;
        s.transition(
            &o.owner,
            &r.export_id,
            r.record_revision,
            &update(&r, DocumentExportPhase::Failed),
        )
        .await
        .unwrap();
        if n >= 4 {
            sqlx::query("INSERT INTO document_export_blobs(export_id,kind,page_no,sha256,bytes) VALUES(?,'pdf',0,?,x'25')").bind(&r.export_id).bind("a".repeat(64)).execute(&p).await.unwrap();
        }
    }
    let r = rendering(&s, &o).await;
    DocumentExportStorePort::commit_ready(
        &s,
        &o.owner,
        &r.export_id,
        r.record_revision,
        &bundle(&r),
    )
    .await
    .unwrap();
    s.close().await;
    let now = Arc::new(AtomicI64::new(
        (time::OffsetDateTime::now_utc() + time::Duration::days(2)).unix_timestamp(),
    ));
    let clock = now.clone();
    let s = SqliteAccessStore::connect_with_clock(
        &d.path().join("access.sqlite3"),
        Arc::new(move || {
            time::OffsetDateTime::from_unix_timestamp(clock.load(Ordering::SeqCst)).unwrap()
        }),
    )
    .await
    .unwrap();
    s.reconcile(&o.owner).await.unwrap();
    let count = || {
        sqlx::query_scalar::<_,i64>("SELECT count(*) FROM document_export_blobs b JOIN document_exports e ON e.export_id=b.export_id WHERE e.phase='failed'").fetch_one(&p)
    };
    assert_eq!(count().await.unwrap(), 4);
    s.reconcile(&o.owner).await.unwrap();
    assert_eq!(count().await.unwrap(), 4);
    now.fetch_add(61, Ordering::SeqCst);
    s.reconcile(&o.owner).await.unwrap();
    assert_eq!(count().await.unwrap(), 0);
    assert!(s
        .blob(&o.owner, &r.export_id, DocumentBlobKind::Pdf, 0)
        .await
        .is_ok());
    assert_eq!(
        s.list(
            &o.owner,
            &o.output_id,
            &PageQuery::new(50, None, None).unwrap()
        )
        .await
        .unwrap()
        .items
        .len(),
        25
    );
    p.close().await;
}

#[tokio::test]
async fn stored_blob_and_published_digest_must_agree_on_every_read() {
    let (d, s, o) = setup().await;
    let r = rendering(&s, &o).await;
    let b = bundle(&r);
    let mut ready =
        DocumentExportStorePort::commit_ready(&s, &o.owner, &r.export_id, r.record_revision, &b)
            .await
            .unwrap();
    let p = pool(&d).await;
    ready.pdf_sha256 = Some("f".repeat(64));
    sqlx::query("UPDATE document_exports SET body=? WHERE export_id=?")
        .bind(serde_json::to_string(&ready).unwrap())
        .bind(&r.export_id)
        .execute(&p)
        .await
        .unwrap();
    assert_eq!(
        s.blob(&o.owner, &r.export_id, DocumentBlobKind::Pdf, 0)
            .await
            .unwrap_err()
            .code,
        "invalid_result"
    );
    ready.pdf_sha256 = Some(document_sha256(b.pdf()));
    sqlx::query("UPDATE document_exports SET body=? WHERE export_id=?")
        .bind(serde_json::to_string(&ready).unwrap())
        .bind(&r.export_id)
        .execute(&p)
        .await
        .unwrap();
    sqlx::query("UPDATE document_export_blobs SET sha256=? WHERE export_id=? AND kind='pdf'")
        .bind("e".repeat(64))
        .bind(&r.export_id)
        .execute(&p)
        .await
        .unwrap();
    assert_eq!(
        s.blob(&o.owner, &r.export_id, DocumentBlobKind::Pdf, 0)
            .await
            .unwrap_err()
            .code,
        "invalid_result"
    );
    p.close().await;
}

#[tokio::test]
async fn sqlite_checks_reject_cross_owner_parent_and_invalid_blob_keys() {
    let (d, s, o) = setup().await;
    let r = reserve(&s, &o).await;
    let p = pool(&d).await;
    let mut connection = p.acquire().await.unwrap();
    connection.execute("PRAGMA foreign_keys=ON").await.unwrap();
    assert!(
        sqlx::query("UPDATE document_exports SET owner='other' WHERE export_id=?")
            .bind(&r.export_id)
            .execute(&mut *connection)
            .await
            .is_err()
    );
    for (kind, page) in [("pdf", 1), ("page_png", 0), ("page_png", 21), ("html", 0)] {
        assert!(sqlx::query("INSERT INTO document_export_blobs(export_id,kind,page_no,sha256,bytes) VALUES(?,?,?,?,x'25')").bind(&r.export_id).bind(kind).bind(page).bind("a".repeat(64)).execute(&mut *connection).await.is_err());
    }
    drop(connection);
    p.close().await;
}
