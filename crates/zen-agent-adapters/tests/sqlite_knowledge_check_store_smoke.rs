use anyhow::Result;
use sqlx::Row;
use time::{macros::datetime, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{KnowledgeBackendId, KnowledgeReasonCode};
use zen_agent_ports::{
    KnowledgeCheckEvidence, KnowledgeCheckLatencyBucket, KnowledgeCheckState,
    KnowledgeCheckStorePort,
};

#[tokio::test]
async fn knowledge_check_store_upserts_and_reads_latest() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let database_url = sqlite_url(temp.path().join("knowledge-check.sqlite3"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let backend_id = KnowledgeBackendId::new("docs")?;

    store
        .upsert_latest(evidence(
            backend_id.clone(),
            datetime!(2026-07-28 10:00 UTC),
            KnowledgeCheckState::Degraded,
        ))
        .await?;
    let ready = evidence(
        backend_id.clone(),
        datetime!(2026-07-28 10:01 UTC),
        KnowledgeCheckState::Ready,
    );
    store.upsert_latest(ready.clone()).await?;

    assert_eq!(store.latest(&backend_id).await?, Some(ready));
    Ok(())
}

#[tokio::test]
async fn older_check_cannot_replace_newer_evidence() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let database_url = sqlite_url(temp.path().join("knowledge-check-monotonic.sqlite3"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let backend_id = KnowledgeBackendId::new("docs")?;
    let newest = evidence(
        backend_id.clone(),
        datetime!(2026-07-28 10:05 UTC),
        KnowledgeCheckState::Ready,
    );
    store.upsert_latest(newest.clone()).await?;
    store
        .upsert_latest(evidence(
            backend_id.clone(),
            datetime!(2026-07-28 10:00 UTC),
            KnowledgeCheckState::Blocked,
        ))
        .await?;

    assert_eq!(store.latest(&backend_id).await?, Some(newest));
    Ok(())
}

#[tokio::test]
async fn list_latest_is_backend_id_ordered_and_survives_reconnect() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let database_url = sqlite_url(temp.path().join("knowledge-check-reconnect.sqlite3"));
    {
        let store = SqliteRuntimeStateStore::connect(&database_url).await?;
        store
            .upsert_latest(evidence(
                KnowledgeBackendId::new("zeta")?,
                datetime!(2026-07-28 10:00 UTC),
                KnowledgeCheckState::Degraded,
            ))
            .await?;
        store
            .upsert_latest(evidence(
                KnowledgeBackendId::new("alpha")?,
                datetime!(2026-07-28 10:01 UTC),
                KnowledgeCheckState::Ready,
            ))
            .await?;
    }

    let reopened = SqliteRuntimeStateStore::connect(&database_url).await?;
    let latest = reopened.list_latest().await?;
    assert_eq!(
        latest
            .iter()
            .map(|item| item.backend_id.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "zeta"]
    );
    Ok(())
}

#[tokio::test]
async fn knowledge_check_schema_contains_no_content_or_secret_columns() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let database_url = sqlite_url(temp.path().join("knowledge-check-schema.sqlite3"));
    let _store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let pool = sqlx::SqlitePool::connect(&database_url).await?;
    let rows = sqlx::query("PRAGMA table_info(knowledge_check_evidence)")
        .fetch_all(&pool)
        .await?;
    let columns = rows
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect::<Vec<_>>();

    for forbidden in [
        "query",
        "excerpt",
        "document",
        "content",
        "path",
        "credential",
        "vector",
        "message",
        "metadata",
    ] {
        assert!(
            columns.iter().all(|column| !column.contains(forbidden)),
            "forbidden column {forbidden} in {columns:?}"
        );
    }
    Ok(())
}

fn evidence(
    backend_id: KnowledgeBackendId,
    checked_at: OffsetDateTime,
    state: KnowledgeCheckState,
) -> KnowledgeCheckEvidence {
    KnowledgeCheckEvidence {
        backend_id,
        state,
        reason_code: match state {
            KnowledgeCheckState::Ready => KnowledgeReasonCode::BackendCheckReady,
            KnowledgeCheckState::Degraded => KnowledgeReasonCode::BackendFailed,
            KnowledgeCheckState::Blocked => KnowledgeReasonCode::BackendTrustBlocked,
        },
        inspected_count: 3,
        readable_count: if state == KnowledgeCheckState::Ready {
            3
        } else {
            2
        },
        failure_count: if state == KnowledgeCheckState::Ready {
            0
        } else {
            1
        },
        latency_bucket: KnowledgeCheckLatencyBucket::Under50Ms,
        checked_at,
    }
}

fn sqlite_url(path: std::path::PathBuf) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
