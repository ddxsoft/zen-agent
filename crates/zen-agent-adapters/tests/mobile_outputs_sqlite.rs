use serde_json::{json, Value};
use sqlx::{Executor, SqlitePool};
use uuid::Uuid;
use zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::{mobile_access::AccessStorePort, mobile_outputs::OutputStorePort};
fn owner(n: &str) -> OwnerKey {
    OwnerKey::new("https://issuer.test", n, "instance").unwrap()
}
fn command() -> OutputCommand {
    OutputCommand {
        client_output_id: Uuid::new_v4().to_string(),
        preset_id: "plain-text".into(),
        preset_revision: "1".into(),
        artifact_refs: vec![
            ArtifactRef {
                artifact_id: Uuid::new_v4().to_string(),
            },
            ArtifactRef {
                artifact_id: Uuid::new_v4().to_string(),
            },
        ],
        question: "A generic research question".into(),
    }
}
fn frozen(s: &str) -> FrozenOutputContext {
    FrozenOutputContext::from_value(json!({"sources":[{"text":s}]})).unwrap()
}
fn record(c: OutputClaim) -> OutputRecord {
    match c {
        OutputClaim::Created(r) | OutputClaim::Replay(r) => r,
    }
}
async fn setup() -> (tempfile::TempDir, SqliteAccessStore, OwnerKey, String) {
    let d = tempfile::tempdir().unwrap();
    let s = SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .unwrap();
    let o = owner("a");
    let id = Uuid::new_v4().to_string();
    s.bind_session(&o, &id, None).await.unwrap();
    (d, s, o, id)
}
async fn accepted(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
    c: &OutputCommand,
) -> OutputRecord {
    record(
        s.claim_output(
            o,
            id,
            c,
            &frozen("fixed"),
            &"a".repeat(64),
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap(),
    )
}
async fn generated(s: &SqliteAccessStore, o: &OwnerKey, r: OutputRecord) -> OutputRecord {
    let r = s
        .cas_output(
            o,
            &r.output_id,
            r.record_revision,
            &OutputUpdate::phase(OutputPhase::Generating),
        )
        .await
        .unwrap();
    let mut update = OutputUpdate::phase(OutputPhase::Validating);
    update.generation_result =
        Some(GenerationResult::new("{}".into(), None, "b".repeat(64), None).unwrap());
    s.cas_output(o, &r.output_id, r.record_revision, &update)
        .await
        .unwrap()
}
fn proof(r: &OutputRecord) -> ValidatedOutput {
    let generation = r.generation_result.clone().unwrap();
    let validation = ValidationResult {
        valid: true,
        context_sha256: r.frozen.sha256().into(),
        document_sha256: generation.sha256(),
        validator_binding: "plain-validator".into(),
        validator_revision: "1".into(),
        payload: json!({"data":{"valid":true}}),
    };
    let document = json!({"draft":{},"context":serde_json::from_str::<Value>(r.frozen.json()).unwrap(),"provenance":{"validator":"plain-validator"}});
    ValidatedOutput::new(&r.frozen, generation, validation, document).unwrap()
}
#[tokio::test]
async fn same_key_replays_frozen_winner_even_when_current_preset_changes() {
    let (_d, s, o, id) = setup().await;
    let c = command();
    let first = accepted(&s, &o, &id, &c).await;
    let replay = record(
        s.claim_output(
            &o,
            &id,
            &c,
            &frozen("new text must not replace old"),
            &"c".repeat(64),
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap(),
    );
    assert_eq!(first.output_id, replay.output_id);
    assert_eq!(first.frozen.json(), replay.frozen.json());
    let mut different = c.clone();
    different.question += "changed";
    assert_eq!(
        s.claim_output(
            &o,
            &id,
            &different,
            &frozen("new"),
            "x",
            &Uuid::new_v4().to_string()
        )
        .await
        .unwrap_err()
        .status,
        409
    );
}
#[tokio::test]
async fn concurrent_first_claims_return_one_record_and_one_evidence_set() {
    let (_d, s, o, id) = setup().await;
    let c = command();
    let a = frozen("winner-a");
    let b = frozen("winner-b");
    let ta = Uuid::new_v4().to_string();
    let tb = Uuid::new_v4().to_string();
    let (left, right) = tokio::join!(
        s.claim_output(&o, &id, &c, &a, "preset", &ta),
        s.claim_output(&o, &id, &c, &b, "preset", &tb)
    );
    let left = left.unwrap();
    let right = right.unwrap();
    assert_eq!(
        usize::from(matches!(left, OutputClaim::Created(_)))
            + usize::from(matches!(right, OutputClaim::Created(_))),
        1
    );
    let left = record(left);
    let right = record(right);
    assert_eq!(left.output_id, right.output_id);
    assert_eq!(left.frozen.json(), right.frozen.json());
}
#[tokio::test]
async fn outputs_and_messages_share_the_same_owned_session_slot() {
    let (_d, s, o, id) = setup().await;
    accepted(&s, &o, &id, &command()).await;
    let msg = MessageCommand {
        client_message_id: Uuid::new_v4().to_string(),
        text: "ordinary message".into(),
        context_refs: vec![],
    };
    assert_eq!(
        s.claim_message(&o, &id, &msg, "digest", &Uuid::new_v4().to_string())
            .await
            .unwrap_err()
            .status,
        409
    );
    assert!(s
        .claim_output(
            &owner("b"),
            &id,
            &command(),
            &frozen("x"),
            "p",
            &Uuid::new_v4().to_string()
        )
        .await
        .is_err());
}
#[tokio::test]
async fn ready_is_atomic_immutable_owned_and_survives_reopen() {
    let (d, s, o, id) = setup().await;
    let r = generated(&s, &o, accepted(&s, &o, &id, &command()).await).await;
    let ready = s
        .commit_ready(&o, &r.output_id, r.record_revision, &proof(&r))
        .await
        .unwrap();
    assert_eq!(ready.phase, OutputPhase::Ready);
    assert!(s
        .cas_output(
            &o,
            &ready.output_id,
            ready.record_revision,
            &OutputUpdate::phase(OutputPhase::Generating)
        )
        .await
        .is_err());
    assert!(s
        .get_output(&owner("b"), &ready.output_id)
        .await
        .unwrap()
        .is_none());
    let page = s.list_outputs(&o, &PageQuery::default()).await.unwrap();
    assert_eq!(page.items.len(), 1);
    s.close().await;
    let s = SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .unwrap();
    assert_eq!(
        s.get_output(&o, &ready.output_id)
            .await
            .unwrap()
            .unwrap()
            .document,
        ready.document
    );
    assert_eq!(s.reconcile_outputs(&o).await.unwrap(), 0);
}
#[tokio::test]
async fn cancellation_wins_commit_without_clearing_unconfirmed_execution() {
    let (_d, s, o, id) = setup().await;
    let r = generated(&s, &o, accepted(&s, &o, &id, &command()).await).await;
    let a = s.get_admission(&o, &id, &r.turn_id).await.unwrap().unwrap();
    s.compare_and_set_turn(
        &o,
        &a.turn_id,
        a.revision,
        &TurnUpdate {
            status: PublicTurnStatus::Cancelling,
            owner_epoch: s.epoch(),
            execution_blocked: true,
            final_message_id: None,
            reason_code: None,
        },
    )
    .await
    .unwrap();
    assert!(s
        .commit_ready(&o, &r.output_id, r.record_revision, &proof(&r))
        .await
        .is_err());
    assert!(
        s.get_admission(&o, &id, &r.turn_id)
            .await
            .unwrap()
            .unwrap()
            .execution_blocked
    );
    assert!(s
        .get_output(&o, &r.output_id)
        .await
        .unwrap()
        .unwrap()
        .document
        .is_none());
}
#[tokio::test]
async fn storage_failure_never_commits_a_formal_document() {
    let (d, s, o, id) = setup().await;
    let r = generated(&s, &o, accepted(&s, &o, &id, &command()).await).await;
    let pool = SqlitePool::connect(&format!(
        "sqlite://{}",
        d.path().join("access.sqlite3").display()
    ))
    .await
    .unwrap();
    pool.execute("CREATE TRIGGER fail_ready BEFORE UPDATE ON outputs WHEN NEW.phase='ready' BEGIN SELECT RAISE(ABORT,'disk full'); END;").await.unwrap();
    assert!(s
        .commit_ready(&o, &r.output_id, r.record_revision, &proof(&r))
        .await
        .is_err());
    let ready_count: i64 = sqlx::query_scalar("SELECT count(*) FROM outputs WHERE phase='ready'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ready_count, 0);
    assert!(s
        .get_output(&o, &r.output_id)
        .await
        .unwrap()
        .unwrap()
        .document
        .is_none());
    pool.close().await;
}
#[tokio::test]
async fn recovery_follows_admission_without_replaying_generation() {
    let (d, s, o, id) = setup().await;
    let r = generated(&s, &o, accepted(&s, &o, &id, &command()).await).await;
    let epoch = s.epoch();
    s.close().await;
    let s = SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .unwrap();
    s.recover_unfinished(&o, epoch, time::OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert_eq!(s.reconcile_outputs(&o).await.unwrap(), 1);
    let restored = s.get_output(&o, &r.output_id).await.unwrap().unwrap();
    assert_eq!(restored.phase, OutputPhase::Interrupted);
    assert!(restored.generation_result.is_some());
    assert_eq!(restored.frozen.json(), r.frozen.json());
    assert!(
        s.get_admission(&o, &id, &r.turn_id)
            .await
            .unwrap()
            .unwrap()
            .execution_blocked
    );
}
#[tokio::test]
async fn schema1_upgrade_keeps_artifacts_and_messages_and_unknown_schema_is_not_deleted() {
    let (d, s, o, id) = setup().await;
    let msg = MessageCommand {
        client_message_id: Uuid::new_v4().to_string(),
        text: "old message".into(),
        context_refs: vec![],
    };
    let turn = Uuid::new_v4().to_string();
    s.claim_message(&o, &id, &msg, "old-digest", &turn)
        .await
        .unwrap();
    let binding:ToolBinding=serde_json::from_value(json!({"id":"plain","revision":"1","server_id":"fixture","raw_tool_name":"plain","input_schema":{"path":"s.json","pointer":"/input","sha256":"0".repeat(64)},"output_schema":{"path":"s.json","pointer":"/output","sha256":"1".repeat(64)},"content_kind":"plain","request_id_pointer":"/request_id","version_assertions":[],"max_mcp_result_bytes":24576,"max_executor_bytes":65536})).unwrap();
    let result = VerifiedToolResult {
        payload: json!({"text":"old immutable original"}),
        schema_digest: "1".repeat(64),
        binding_revision: "1".into(),
        mcp_bytes: 100,
        executor_bytes: 200,
    };
    let receipt = s
        .commit_receipt(&o, &binding, "legacy", "legacy-digest", &result)
        .await
        .unwrap();
    let original = s
        .save_artifact(&o, &receipt.id, None, time::OffsetDateTime::now_utc())
        .await
        .unwrap()
        .artifact;
    s.close().await;
    let url = format!("sqlite://{}", d.path().join("access.sqlite3").display());
    let pool = SqlitePool::connect(&url).await.unwrap();
    pool.execute("DROP TABLE document_export_blobs;DROP TABLE document_exports;DROP TABLE outputs;PRAGMA user_version=1;")
        .await
        .unwrap();
    pool.close().await;
    let upgraded = SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .unwrap();
    assert!(upgraded
        .get_admission(&o, &id, &turn)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        upgraded
            .get_artifact(&o, &original.id)
            .await
            .unwrap()
            .unwrap()
            .content
            .payload,
        original.content.payload
    );
    upgraded.close().await;
    let pool = SqlitePool::connect(&url).await.unwrap();
    let v: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(v, 3);
    pool.execute("PRAGMA user_version=4").await.unwrap();
    pool.close().await;
    assert!(SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .is_err());
    let pool = SqlitePool::connect(&url).await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM message_admissions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    pool.close().await;
}
#[tokio::test]
async fn failed_schema1_migration_rolls_back_version_and_existing_rows() {
    let (d, s, _o, _id) = setup().await;
    s.close().await;
    let url = format!("sqlite://{}", d.path().join("access.sqlite3").display());
    let pool = SqlitePool::connect(&url).await.unwrap();
    pool.execute("PRAGMA user_version=1").await.unwrap();
    pool.close().await;
    assert!(SqliteAccessStore::connect(&d.path().join("access.sqlite3"))
        .await
        .is_err());
    let pool = SqlitePool::connect(&url).await.unwrap();
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(version, 1);
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM session_owners")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sessions, 1);
    pool.close().await;
}

#[tokio::test]
async fn output_cursor_is_bound_to_owner_and_output_scope() {
    let (_d, s, o, id) = setup().await;
    accepted(&s, &o, &id, &command()).await;
    let second = Uuid::new_v4().to_string();
    s.bind_session(&o, &second, None).await.unwrap();
    accepted(&s, &o, &second, &command()).await;
    let page = s
        .list_outputs(&o, &PageQuery::new(1, None, None).unwrap())
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    let cursor = page.next_cursor.unwrap();
    assert!(s
        .list_outputs(
            &owner("b"),
            &PageQuery::new(1, Some(cursor.clone()), None).unwrap()
        )
        .await
        .is_err());
    assert!(s
        .list_artifacts(&o, &PageQuery::new(1, Some(cursor.clone()), None).unwrap())
        .await
        .is_err());
    let next = s
        .list_outputs(&o, &PageQuery::new(1, Some(cursor), None).unwrap())
        .await
        .unwrap();
    assert_ne!(next.items[0].output_id, page.items[0].output_id);
}
