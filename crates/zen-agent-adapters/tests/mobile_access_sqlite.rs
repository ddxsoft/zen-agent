use serde_json::json;
use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc,
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_access::AccessStorePort;
fn owner(name: &str) -> OwnerKey {
    OwnerKey::new("https://issuer.test", name, "instance").unwrap()
}
fn binding() -> ToolBinding {
    serde_json::from_value(json!({"id":"echo","revision":"v1","server_id":"fixture","raw_tool_name":"echo","input_schema":{"path":"schema.json","pointer":"/input","sha256":"0".repeat(64)},"output_schema":{"path":"schema.json","pointer":"/output","sha256":"1".repeat(64)},"content_kind":"echo","request_id_pointer":"/request_id","version_assertions":[],"max_mcp_result_bytes":24576,"max_executor_bytes":65536})).unwrap()
}
fn verified() -> VerifiedToolResult {
    VerifiedToolResult {
        payload: json!({"value":0.9741978540146911,"release":"v1"}),
        schema_digest: "1".repeat(64),
        binding_revision: "v1".into(),
        mcp_bytes: 200,
        executor_bytes: 500,
    }
}
fn start() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_792_800_000).unwrap()
}
async fn fixture() -> (tempfile::TempDir, SqliteAccessStore, Arc<AtomicI64>) {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(AtomicI64::new(start().unix_timestamp()));
    let c = clock.clone();
    let store = SqliteAccessStore::connect_with_clock(
        &dir.path().join("access.sqlite3"),
        Arc::new(move || OffsetDateTime::from_unix_timestamp(c.load(Ordering::SeqCst)).unwrap()),
    )
    .await
    .unwrap();
    (dir, store, clock)
}
#[tokio::test]
async fn receipt_same_key_same_body_replays_and_different_body_conflicts() {
    let (_d, s, _) = fixture().await;
    let a = owner("a");
    let b = binding();
    let v = verified();
    let r = s.commit_receipt(&a, &b, "r1", "digest", &v).await.unwrap();
    assert_eq!(
        s.commit_receipt(&a, &b, "r1", "digest", &v)
            .await
            .unwrap()
            .id,
        r.id
    );
    assert_eq!(
        s.commit_receipt(&a, &b, "r1", "changed", &v)
            .await
            .unwrap_err()
            .status,
        409
    );
    let mut newer = b.clone();
    newer.revision = "v2".into();
    let mut nv = v.clone();
    nv.binding_revision = "v2".into();
    assert_eq!(
        s.commit_receipt(&a, &newer, "r1", "digest", &nv)
            .await
            .unwrap_err()
            .status,
        409
    );
    assert_eq!(
        s.find_receipt(&a, "echo", "r1", "digest", start())
            .await
            .unwrap()
            .unwrap()
            .id,
        r.id
    );
    assert!(s
        .get_receipt(&owner("b"), &r.id, start())
        .await
        .unwrap()
        .is_none());
    let rb = s
        .commit_receipt(&owner("b"), &b, "r1", "digest", &v)
        .await
        .unwrap();
    assert_ne!(rb.id, r.id);
}
#[tokio::test]
async fn artifact_copies_body_and_survives_receipt_cleanup() {
    let (d, s, c) = fixture().await;
    let a = owner("a");
    let v = verified();
    let r = s
        .commit_receipt(&a, &binding(), "r1", "digest", &v)
        .await
        .unwrap();
    let saved = s
        .save_artifact(&a, &r.id, Some("immutable"), start())
        .await
        .unwrap();
    assert_eq!(
        s.get_receipt(
            &a,
            &r.id,
            start() + Duration::hours(24) - Duration::nanoseconds(1)
        )
        .await
        .unwrap()
        .unwrap()
        .id,
        r.id
    );
    let expiry = start() + Duration::hours(24);
    assert_eq!(
        s.get_receipt(&a, &r.id, expiry).await.unwrap_err().status,
        410
    );
    assert!(s
        .get_receipt(&owner("b"), &r.id, expiry)
        .await
        .unwrap()
        .is_none());
    assert_eq!(s.cleanup_expired(&a, expiry, 100).await.unwrap(), 1);
    assert_eq!(
        s.find_receipt(&a, "echo", "r1", "digest", expiry)
            .await
            .unwrap_err()
            .status,
        410
    );
    c.store(
        (start() + Duration::days(7)).unix_timestamp(),
        Ordering::SeqCst,
    );
    assert_eq!(
        s.cleanup_expired(&a, start() + Duration::days(7), 100)
            .await
            .unwrap(),
        1
    );
    assert!(s
        .get_receipt(&a, &r.id, start() + Duration::days(7))
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        s.get_artifact(&a, &saved.artifact.id)
            .await
            .unwrap()
            .unwrap()
            .content
            .payload,
        v.payload
    );
    assert_eq!(
        s.save_artifact(&a, &r.id, Some("immutable"), start() + Duration::days(7))
            .await
            .unwrap()
            .artifact
            .id,
        saved.artifact.id
    );
    let fresh = s
        .commit_receipt(&a, &binding(), "r1", "digest", &v)
        .await
        .unwrap();
    assert_ne!(fresh.id, r.id);
    s.close().await;
    let reopened = SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .unwrap();
    assert_eq!(
        reopened
            .get_artifact(&a, &saved.artifact.id)
            .await
            .unwrap()
            .unwrap()
            .content
            .payload,
        v.payload
    );
}
#[tokio::test]
async fn artifact_same_source_is_immutable_and_idempotent() {
    let (_d, s, _) = fixture().await;
    let a = owner("a");
    let r = s
        .commit_receipt(&a, &binding(), "r", "digest", &verified())
        .await
        .unwrap();
    let first = s
        .save_artifact(&a, &r.id, Some("first"), start())
        .await
        .unwrap();
    assert!(first.created);
    assert!(
        !s.save_artifact(&a, &r.id, Some("first"), start())
            .await
            .unwrap()
            .created
    );
    assert_eq!(
        s.save_artifact(&a, &r.id, Some("changed"), start())
            .await
            .unwrap_err()
            .status,
        409
    );
    assert_eq!(
        s.save_artifact(&owner("b"), &r.id, Some("first"), start())
            .await
            .unwrap_err()
            .status,
        404
    );
    assert_eq!(
        s.get_artifact(&a, &first.artifact.id)
            .await
            .unwrap()
            .unwrap()
            .title
            .as_deref(),
        Some("first")
    );
}
#[tokio::test]
async fn owner_filter_applies_to_get_list_cursor_and_context() {
    let (_d, s, _) = fixture().await;
    let a = owner("a");
    let b = owner("b");
    for (n, o) in [("1", &a), ("2", &a), ("3", &a), ("1", &b)] {
        let r = s
            .commit_receipt(o, &binding(), n, "same-digest", &verified())
            .await
            .unwrap();
        s.save_artifact(o, &r.id, None, start()).await.unwrap();
    }
    let q = PageQuery::new(1, None, Some("echo".into())).unwrap();
    let p = s.list_artifacts(&a, &q).await.unwrap();
    assert_eq!(p.items.len(), 1);
    let cursor = p.next_cursor.unwrap();
    let next = PageQuery::new(1, Some(cursor.clone()), Some("echo".into())).unwrap();
    let p2 = s.list_artifacts(&a, &next).await.unwrap();
    assert_ne!(p2.items[0].id, p.items[0].id);
    assert!(s.get_artifact(&b, &p.items[0].id).await.unwrap().is_none());
    assert_eq!(s.list_artifacts(&b, &next).await.unwrap_err().status, 422);
    assert_eq!(
        s.list_artifacts(
            &a,
            &PageQuery::new(1, Some(cursor.clone()), Some("other".into())).unwrap()
        )
        .await
        .unwrap_err()
        .status,
        422
    );
    let mut bad = cursor.into_bytes();
    bad[0] = if bad[0] == b'A' { b'B' } else { b'A' };
    assert_eq!(
        s.list_artifacts(
            &a,
            &PageQuery::new(
                1,
                Some(String::from_utf8(bad).unwrap()),
                Some("echo".into())
            )
            .unwrap()
        )
        .await
        .unwrap_err()
        .status,
        422
    );
    let bad = PageQuery {
        limit: 101,
        cursor: None,
        kind: None,
    };
    assert_eq!(s.list_artifacts(&a, &bad).await.unwrap_err().status, 422);
}
#[tokio::test]
async fn parallel_save_and_cleanup_are_transactional() {
    let (_d, s, _) = fixture().await;
    let a = owner("a");
    let r = s
        .commit_receipt(&a, &binding(), "r", "digest", &verified())
        .await
        .unwrap();
    let (one, two) = tokio::join!(
        s.save_artifact(&a, &r.id, None, start()),
        s.save_artifact(&a, &r.id, None, start())
    );
    let one = one.unwrap();
    let two = two.unwrap();
    assert_eq!(one.artifact.id, two.artifact.id);
    assert_ne!(one.created, two.created);
    let (saved, cleaned) = tokio::join!(
        s.save_artifact(&a, &r.id, None, start() + Duration::days(8)),
        s.cleanup_expired(&a, start() + Duration::days(8), 100)
    );
    assert_eq!(saved.unwrap().artifact.id, one.artifact.id);
    assert_eq!(cleaned.unwrap(), 1);
    assert_eq!(
        s.list_artifacts(&a, &PageQuery::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    let r = s
        .commit_receipt(&a, &binding(), "r2", "digest", &verified())
        .await
        .unwrap();
    let (saved, cleaned) = tokio::join!(
        s.save_artifact(&a, &r.id, None, start()),
        s.cleanup_expired(&a, start() + Duration::hours(24), 100)
    );
    cleaned.unwrap();
    match saved {
        Ok(v) => assert_eq!(
            s.get_artifact(&a, &v.artifact.id)
                .await
                .unwrap()
                .unwrap()
                .content
                .payload,
            verified().payload
        ),
        Err(e) => assert_eq!(e.status, 410),
    }
}
fn command(id: &str) -> MessageCommand {
    MessageCommand {
        client_message_id: id.into(),
        text: "hello".into(),
        context_refs: vec![],
    }
}
fn record(claim: AdmissionClaim) -> MessageAdmission {
    match claim {
        AdmissionClaim::Created(v) | AdmissionClaim::Replay(v) => v,
    }
}
fn update(r: &MessageAdmission, status: PublicTurnStatus, blocked: bool) -> TurnUpdate {
    TurnUpdate {
        status,
        owner_epoch: r.owner_epoch,
        execution_blocked: blocked,
        final_message_id: None,
        reason_code: None,
    }
}
#[tokio::test]
async fn admission_cas_allows_one_active_turn() {
    let (_d, s, _) = fixture().await;
    let a = owner("a");
    s.bind_session(&a, "session", None).await.unwrap();
    let first_command = command("1");
    let second_command = command("2");
    let (one, two) = tokio::join!(
        s.claim_message(&a, "session", &first_command, "digest", "turn1"),
        s.claim_message(&a, "session", &second_command, "digest", "turn2")
    );
    let r = match (one, two) {
        (Ok(v), Err(e)) | (Err(e), Ok(v)) => {
            assert_eq!(e.status, 409);
            record(v)
        }
        _ => panic!("exactly one active claim required"),
    };
    let replay = s
        .claim_message(
            &a,
            "session",
            &command(&r.client_message_id),
            "digest",
            "different-turn",
        )
        .await
        .unwrap();
    assert!(matches!(replay, AdmissionClaim::Replay(_)));
    assert_eq!(
        s.claim_message(
            &a,
            "session",
            &command(&r.client_message_id),
            "changed",
            "ignored"
        )
        .await
        .unwrap_err()
        .status,
        409
    );
    let running = s
        .compare_and_set_turn(
            &a,
            &r.turn_id,
            r.revision,
            &update(&r, PublicTurnStatus::Running, true),
        )
        .await
        .unwrap();
    assert_eq!(
        s.compare_and_set_turn(
            &a,
            &r.turn_id,
            r.revision,
            &update(&r, PublicTurnStatus::Running, true)
        )
        .await
        .unwrap_err()
        .status,
        409
    );
    let mut wrong = update(&running, PublicTurnStatus::Cancelling, true);
    wrong.owner_epoch = Uuid::new_v4();
    assert_eq!(
        s.compare_and_set_turn(&a, &r.turn_id, running.revision, &wrong)
            .await
            .unwrap_err()
            .status,
        409
    );
    let cancelling = s
        .compare_and_set_turn(
            &a,
            &r.turn_id,
            running.revision,
            &update(&running, PublicTurnStatus::Cancelling, true),
        )
        .await
        .unwrap();
    assert_eq!(
        s.claim_message(&a, "session", &command("3"), "digest", "turn3")
            .await
            .unwrap_err()
            .status,
        409
    );
    let interrupted = s
        .compare_and_set_turn(
            &a,
            &r.turn_id,
            cancelling.revision,
            &update(&cancelling, PublicTurnStatus::Interrupted, true),
        )
        .await
        .unwrap();
    assert!(s
        .compare_and_set_turn(
            &a,
            &r.turn_id,
            interrupted.revision,
            &update(&interrupted, PublicTurnStatus::Interrupted, false)
        )
        .await
        .is_err());
    let stopped = s
        .confirm_stopped(&a, &r.turn_id, "checked old worker exited")
        .await
        .unwrap();
    assert!(!stopped.execution_blocked);
    assert_eq!(stopped.status, PublicTurnStatus::Interrupted);
    assert_eq!(
        s.compare_and_set_turn(
            &a,
            &r.turn_id,
            stopped.revision,
            &update(&stopped, PublicTurnStatus::Running, true)
        )
        .await
        .unwrap_err()
        .status,
        409
    );
    assert!(s
        .claim_message(&a, "session", &command("3"), "digest", "turn3")
        .await
        .is_ok());
    assert!(s
        .get_admission(&owner("b"), "session", &r.turn_id)
        .await
        .unwrap()
        .is_none());
}
#[tokio::test]
async fn restart_fences_old_epoch_and_does_not_replay_work() {
    let (d, s, _) = fixture().await;
    let a = owner("a");
    s.bind_session(&a, "session", None).await.unwrap();
    let r = record(
        s.claim_message(&a, "session", &command("1"), "digest", "turn")
            .await
            .unwrap(),
    );
    let reopened = SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .unwrap();
    assert_ne!(reopened.epoch(), s.epoch());
    assert_eq!(
        reopened
            .recover_unfinished(&a, s.epoch(), start())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        s.compare_and_set_turn(
            &a,
            &r.turn_id,
            r.revision,
            &update(&r, PublicTurnStatus::Running, true)
        )
        .await
        .unwrap_err()
        .status,
        409
    );
    let r = reopened
        .get_admission(&a, "session", "turn")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.status, PublicTurnStatus::Interrupted);
    assert!(r.execution_blocked);
    assert_eq!(
        reopened
            .claim_message(&a, "session", &command("2"), "digest", "turn2")
            .await
            .unwrap_err()
            .status,
        409
    );
}
#[tokio::test]
async fn failed_write_rolls_back_and_busy_is_bounded() {
    use sqlx::{sqlite::SqliteConnectOptions, Row};
    let (d, s, _) = fixture().await;
    let a = owner("a");
    let options = SqliteConnectOptions::new().filename(d.path().join("access.sqlite3"));
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    assert_eq!(
        sqlx::query("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<String, _>(0),
        "wal"
    );
    assert_eq!(
        sqlx::query("PRAGMA user_version")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>(0),
        2
    );
    sqlx::query("CREATE TRIGGER fail_receipt BEFORE INSERT ON receipts BEGIN SELECT RAISE(ABORT,'fixture failure'); END").execute(&pool).await.unwrap();
    assert_eq!(
        s.commit_receipt(&a, &binding(), "r", "digest", &verified())
            .await
            .unwrap_err()
            .status,
        503
    );
    assert_eq!(
        sqlx::query("SELECT count(*) FROM receipts")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>(0),
        0
    );
    sqlx::query("DROP TRIGGER fail_receipt")
        .execute(&pool)
        .await
        .unwrap();
    let tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let e = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        s.commit_receipt(&a, &binding(), "r", "digest", &verified()),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(e.status, 503);
    assert!(e.retryable);
    tx.rollback().await.unwrap();
    assert!(s
        .commit_receipt(&a, &binding(), "r", "digest", &verified())
        .await
        .is_ok());
}
#[tokio::test]
async fn session_and_admission_reads_bind_owner_and_cursor_scope() {
    let (_d, s, _) = fixture().await;
    let a = owner("a");
    let b = owner("b");
    for id in ["one", "two", "three"] {
        s.bind_session(&a, id, None).await.unwrap();
    }
    s.bind_session(&b, "other", None).await.unwrap();
    assert!(s.get_owned_session(&b, "one").await.unwrap().is_none());
    assert_eq!(
        s.list_owned_sessions(&b, &PageQuery::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    let page = s
        .list_owned_sessions(&a, &PageQuery::new(1, None, None).unwrap())
        .await
        .unwrap();
    let q = PageQuery::new(1, page.next_cursor, None).unwrap();
    assert_eq!(s.list_owned_sessions(&b, &q).await.unwrap_err().status, 422);
    let r = record(
        s.claim_message(&a, "one", &command("1"), "digest", "turn")
            .await
            .unwrap(),
    );
    assert_eq!(
        s.list_admissions(&b, "one", &PageQuery::default())
            .await
            .unwrap_err()
            .status,
        404
    );
    assert_eq!(
        s.list_admissions(&a, "one", &PageQuery::default())
            .await
            .unwrap()
            .items[0]
            .turn_id,
        r.turn_id
    );
    assert_eq!(
        s.list_admissions(&a, "one", &q).await.unwrap_err().status,
        422
    );
}
#[tokio::test]
async fn instance_capacity_and_confirmed_terminal_cas_release_only_real_slots() {
    let (_d, s, _) = fixture().await;
    let a = owner("a");
    for id in ["one", "two", "three"] {
        s.bind_session(&a, id, None).await.unwrap();
    }
    let one = record(
        s.claim_message(&a, "one", &command("1"), "digest", "t1")
            .await
            .unwrap(),
    );
    s.claim_message(&a, "two", &command("2"), "digest", "t2")
        .await
        .unwrap();
    assert_eq!(
        s.claim_message(&a, "three", &command("3"), "digest", "t3")
            .await
            .unwrap_err()
            .status,
        429
    );
    let running = s
        .compare_and_set_turn(
            &a,
            &one.turn_id,
            one.revision,
            &update(&one, PublicTurnStatus::Running, true),
        )
        .await
        .unwrap();
    assert!(s
        .compare_and_set_turn(
            &a,
            &one.turn_id,
            running.revision,
            &update(&running, PublicTurnStatus::Succeeded, false)
        )
        .await
        .is_err());
    let mut done = update(&running, PublicTurnStatus::Succeeded, false);
    done.final_message_id = Some("final-message".into());
    s.compare_and_set_turn(&a, &one.turn_id, running.revision, &done)
        .await
        .unwrap();
    assert!(s
        .claim_message(&a, "three", &command("3"), "digest", "t3")
        .await
        .is_ok());
}
#[tokio::test]
async fn cleanup_has_a_hard_hundred_row_batch_limit() {
    let (_d, s, _) = fixture().await;
    let a = owner("a");
    let b = binding();
    let v = verified();
    for i in 0..101 {
        s.commit_receipt(&a, &b, &i.to_string(), "digest", &v)
            .await
            .unwrap();
    }
    assert_eq!(
        s.cleanup_expired(&a, start() + Duration::days(8), 101)
            .await
            .unwrap_err()
            .status,
        422
    );
    assert_eq!(
        s.cleanup_expired(&a, start() + Duration::days(8), 100)
            .await
            .unwrap(),
        100
    );
    assert_eq!(
        s.cleanup_expired(&a, start() + Duration::days(8), 100)
            .await
            .unwrap(),
        1
    );
}
