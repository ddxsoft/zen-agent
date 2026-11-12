use anyhow::Result;
use sqlx::{Row, SqlitePool};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{HistoryStorePort, RuntimeEventStorePort, SessionStorePort};
#[path = "support/v0223_history_read.rs"]
mod read_tests;
#[path = "support/v0223_history_search.rs"]
mod search_tests;

struct Fixture {
    _dir: tempfile::TempDir,
    url: String,
    store: SqliteRuntimeStateStore,
    raw: SqlitePool,
    session: SessionId,
}
async fn fixture() -> Result<Fixture> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("history.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let raw = SqlitePool::connect(&url).await?;
    let session = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session.clone(),
            workspace_id: "one".into(),
            authorization_root: dir.path().into(),
            working_directory: dir.path().into(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    Ok(Fixture {
        _dir: dir,
        url,
        store,
        raw,
        session,
    })
}
async fn append(
    f: &Fixture,
    kind: RuntimeEventKind,
    payload: serde_json::Value,
) -> Result<RuntimeEventRecord> {
    f.store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: f.session.clone(),
            sequence_no: 0,
            event_kind: kind,
            payload_json: payload.to_string(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await
}
async fn drain(store: &SqliteRuntimeStateStore) -> Result<()> {
    for _ in 0..20 {
        if !store.project_page(100).await?.has_more {
            return Ok(());
        }
    }
    anyhow::bail!("projection failed to drain bounded fixture")
}

#[tokio::test]
async fn history_projection_reclaims_retired_generations_in_bounded_pages() -> Result<()> {
    let f = fixture().await?;
    for _ in 0..3 {
        append(
            &f,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"prompt_text":"generation evidence"}),
        )
        .await?;
    }
    for nonce in 0..5 {
        f.store.request_reindex(nonce).await?;
        drain(&f.store).await?;
    }
    let retired:i64=sqlx::query_scalar("SELECT COUNT(*) FROM history_messages WHERE generation NOT IN (SELECT active_generation FROM history_index_metadata)").fetch_one(&f.raw).await?;
    assert_eq!(
        retired, 0,
        "completed retired generations must be reclaimed by bounded projection maintenance"
    );
    let states: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM history_projection_state")
        .fetch_one(&f.raw)
        .await?;
    assert_eq!(states, 1);
    Ok(())
}

#[tokio::test]
async fn history_readiness_does_not_advertise_a_missing_fts_backend() -> Result<()> {
    let f = fixture().await?;
    assert!(!f.store.index_ready().await?);
    drain(&f.store).await?;
    assert!(f.store.index_ready().await?);
    sqlx::query("DROP TABLE history_messages_fts_v2")
        .execute(&f.raw)
        .await?;
    assert!(
        !f.store.index_ready().await?,
        "a completed projection is insufficient when FTS is unavailable"
    );
    Ok(())
}

#[tokio::test]
async fn history_projection_indexes_only_visible_final_messages_with_stable_ids() -> Result<()> {
    let f = fixture().await?;
    let prompt = append(
        &f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":"为何选择方案A？"}),
    )
    .await?;
    append(
        &f,
        RuntimeEventKind::AssistantThinkingDelta,
        serde_json::json!({"delta":"hidden-thinking-sentinel"}),
    )
    .await?;
    append(
        &f,
        RuntimeEventKind::AssistantDelta,
        serde_json::json!({"delta":"draft-sentinel"}),
    )
    .await?;
    append(
        &f,
        RuntimeEventKind::ToolCallCompleted,
        serde_json::json!({"output_json":"hidden-tool-sentinel"}),
    )
    .await?;
    append(
        &f,
        RuntimeEventKind::SessionResumed,
        serde_json::json!({"resumed_from":"not-a-branch"}),
    )
    .await?;
    append(&f, RuntimeEventKind::AssistantTurnCompleted, serde_json::json!({"assistant_text":"选择方案A，因为它支持离线运行。", "turn_id":Uuid::new_v4().to_string()})).await?;
    drain(&f.store).await?;
    let rows = sqlx::query(
        "SELECT message_id,role,body,lineage,provenance FROM history_messages ORDER BY sequence_no",
    )
    .fetch_all(&f.raw)
    .await?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get::<String, _>("role"), "user");
    assert_eq!(rows[1].get::<String, _>("role"), "assistant");
    assert_eq!(
        rows[1].get::<String, _>("body"),
        "选择方案A，因为它支持离线运行。"
    );
    assert_eq!(rows[0].get::<String, _>("lineage"), "unknown");
    assert_eq!(rows[0].get::<String, _>("provenance"), "unknown_turn");
    let id = rows[0].get::<String, _>("message_id");
    assert!(id.contains(&prompt.event_id.0.to_string()));
    let reopened = SqliteRuntimeStateStore::connect(&f.url).await?;
    drain(&reopened).await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT message_id FROM history_messages WHERE role='user'"
        )
        .fetch_one(&f.raw)
        .await?,
        id
    );
    Ok(())
}

#[tokio::test]
async fn history_projection_rolls_back_messages_fts_and_checkpoint_together() -> Result<()> {
    let f = fixture().await?;
    append(
        &f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":"事务证据一"}),
    )
    .await?;
    append(
        &f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":"事务证据二"}),
    )
    .await?;
    f.store.request_reindex(0).await?;
    sqlx::query("CREATE TRIGGER history_test_fail BEFORE INSERT ON history_messages WHEN NEW.sequence_no=2 BEGIN SELECT RAISE(ABORT,'history-test-fault'); END").execute(&f.raw).await?;
    assert!(f.store.project_page(100).await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM history_messages")
            .fetch_one(&f.raw)
            .await?,
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT last_queue_seq FROM history_projection_state")
            .fetch_one(&f.raw)
            .await?,
        0
    );
    sqlx::query("DROP TRIGGER history_test_fail")
        .execute(&f.raw)
        .await?;
    drain(&f.store).await?;
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT COUNT(*) FROM history_messages_fts_v2 WHERE history_messages_fts_v2 MATCH '事务'").fetch_one(&f.raw).await?,2);
    Ok(())
}

#[tokio::test]
async fn history_projection_page_obeys_source_byte_budget() -> Result<()> {
    let f = fixture().await?;
    for _ in 0..3 {
        append(
            &f,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"prompt_text":"字".repeat(66_000)}),
        )
        .await?;
    }
    let first = f.store.project_page(100).await?;
    assert_eq!((first.scanned, first.indexed), (2, 2));
    assert!(first.has_more);
    assert_eq!(f.store.project_page(100).await?.scanned, 1);
    Ok(())
}

#[tokio::test]
async fn history_projection_backfills_100k_old_events_without_missing_pages() -> Result<()> {
    let f = fixture().await?;
    sqlx::query("DROP TRIGGER history_visible_event_enqueue")
        .execute(&f.raw)
        .await?;
    sqlx::query("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<100000) INSERT INTO runtime_events(event_id,session_id,sequence_no,event_kind,payload_json,recorded_at) SELECT printf('%08x-0000-4000-8000-%012x',x,x),?1,x,'UserPromptSubmitted',json_object('prompt_text',printf('bulk 证据编号 %d',x)),'2026-10-29T00:00:00Z' FROM n")
        .bind(f.session.0.to_string()).execute(&f.raw).await?;
    let reopened = SqliteRuntimeStateStore::connect(&f.url).await?;
    let mut scanned = 0;
    for _ in 0..1001 {
        let page = reopened.project_page(100).await?;
        assert!(page.scanned <= 100);
        scanned += page.scanned;
        if !page.has_more {
            break;
        }
    }
    assert_eq!(scanned, 100_000);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(DISTINCT event_id) FROM history_messages")
            .fetch_one(&f.raw)
            .await?,
        100_000
    );
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT COUNT(*) FROM history_messages_fts_v2 WHERE history_messages_fts_v2 MATCH 'bulk'").fetch_one(&f.raw).await?,100_000);
    assert_eq!(reopened.project_page(100).await?.scanned, 0);
    Ok(())
}

#[tokio::test]
async fn history_projection_checkpoint_survives_late_timestamps_and_vacuum() -> Result<()> {
    let f = fixture().await?;
    for _ in 0..101 {
        append(
            &f,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"prompt_text":"初始证据"}),
        )
        .await?;
    }
    let first = f.store.project_page(100).await?;
    assert_eq!(first.scanned, 100);
    assert!(first.has_more);
    sqlx::query("VACUUM").execute(&f.raw).await?;
    let mut old = append(
        &f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":"晚到但时间更早"}),
    )
    .await?;
    old.recorded_at = OffsetDateTime::UNIX_EPOCH;
    sqlx::query("UPDATE runtime_events SET recorded_at='1970-01-01T00:00:00Z' WHERE event_id=?")
        .bind(old.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    let reopened = SqliteRuntimeStateStore::connect(&f.url).await?;
    drain(&reopened).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM history_messages")
            .fetch_one(&f.raw)
            .await?,
        102
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM history_event_queue")
            .fetch_one(&f.raw)
            .await?,
        102
    );
    Ok(())
}

#[tokio::test]
async fn history_projection_skips_poison_and_secret_sources_without_stalling() -> Result<()> {
    let f = fixture().await?;
    let invalid = append(
        &f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":"invalid-json-fixture"}),
    )
    .await?;
    sqlx::query("UPDATE runtime_events SET payload_json='{' WHERE event_id=?")
        .bind(invalid.event_id.0.to_string())
        .execute(&f.raw)
        .await?;
    append(
        &f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":"api_key=hidden-secret-sentinel"}),
    )
    .await?;
    append(
        &f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":"大".repeat(100_000)}),
    )
    .await?;
    append(
        &f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"wrong_field":"invalid"}),
    )
    .await?;
    append(
        &f,
        RuntimeEventKind::UserPromptSubmitted,
        serde_json::json!({"prompt_text":"安全可见的原文"}),
    )
    .await?;
    let progress = f.store.project_page(100).await?;
    assert_eq!(
        (progress.scanned, progress.indexed, progress.skipped),
        (5, 1, 4)
    );
    assert!(!progress.has_more);
    assert_eq!(f.store.project_page(100).await?.scanned, 0);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT body FROM history_messages")
            .fetch_one(&f.raw)
            .await?,
        "安全可见的原文"
    );
    Ok(())
}

#[tokio::test]
async fn history_reindex_is_idempotent_and_preserves_active_generation_until_complete() -> Result<()>
{
    let f = fixture().await?;
    for _ in 0..101 {
        append(
            &f,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"prompt_text":"重建资料"}),
        )
        .await?;
    }
    drain(&f.store).await?;
    let active = sqlx::query_scalar::<_, String>(
        "SELECT active_generation FROM history_index_metadata WHERE singleton=1",
    )
    .fetch_one(&f.raw)
    .await?;
    f.store.request_reindex(7).await?;
    let building = sqlx::query_scalar::<_, String>(
        "SELECT building_generation FROM history_index_metadata WHERE singleton=1",
    )
    .fetch_one(&f.raw)
    .await?;
    f.store.request_reindex(7).await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT building_generation FROM history_index_metadata WHERE singleton=1"
        )
        .fetch_one(&f.raw)
        .await?,
        building
    );
    assert!(f.store.project_page(100).await?.has_more);
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT active_generation FROM history_index_metadata WHERE singleton=1"
        )
        .fetch_one(&f.raw)
        .await?,
        active
    );
    drain(&f.store).await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT active_generation FROM history_index_metadata WHERE singleton=1"
        )
        .fetch_one(&f.raw)
        .await?,
        building
    );
    Ok(())
}
