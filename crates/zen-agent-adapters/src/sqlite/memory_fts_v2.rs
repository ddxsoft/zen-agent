use anyhow::Result;
use sqlx::{Row, Sqlite, Transaction};
use std::sync::{
    atomic::{AtomicI64, Ordering},
    Mutex,
};
use zen_agent_domain::{retrieval_terms, MemoryFtsBackfillStatus, RETRIEVAL_LEXICAL_REVISION};

use super::SqliteRuntimeStateStore;

static NEXT_CONN_STAMP: AtomicI64 = AtomicI64::new(1);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FtsReadinessCounters {
    pub full_v2_scans: u64,
    pub fast_v2_hits: u64,
    pub external_invalidations: u64,
}

#[derive(Debug, Clone, Copy)]
struct VerifiedGeneration {
    conn_stamp: i64,
    data_version: i64,
    ready: bool,
}

#[derive(Debug, Default)]
pub(crate) struct FtsReadinessCache {
    inner: Mutex<FtsReadinessCacheInner>,
}

#[derive(Debug, Default)]
struct FtsReadinessCacheInner {
    verified: Option<VerifiedGeneration>,
    counters: FtsReadinessCounters,
}

impl FtsReadinessCache {
    pub(crate) fn counters(&self) -> FtsReadinessCounters {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .counters
    }

    pub(crate) fn reset_counters(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .counters = FtsReadinessCounters::default();
    }

    pub(super) fn invalidate_unready(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        // A controlled write can repair missing coverage without changing the writer's
        // data_version. Forget negative results before releasing the transaction.
        if guard.verified.is_some_and(|generation| !generation.ready) {
            guard.verified = None;
        }
    }

    fn cached_readiness(&self, conn_stamp: i64, data_version: i64) -> Option<bool> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(generation) = guard.verified {
            if generation.conn_stamp == conn_stamp && generation.data_version == data_version {
                guard.counters.fast_v2_hits += 1;
                return Some(generation.ready);
            }
            guard.verified = None;
            guard.counters.external_invalidations += 1;
        }
        guard.counters.full_v2_scans += 1;
        None
    }

    pub(super) fn publish(&self, conn_stamp: i64, data_version: i64, ready: bool) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .verified = Some(VerifiedGeneration {
            conn_stamp,
            data_version,
            ready,
        });
    }
}

pub(super) async fn connection_stamp_on(connection: &mut sqlx::SqliteConnection) -> Result<i64> {
    let existing: i64 = sqlx::query_scalar("PRAGMA temp.user_version")
        .fetch_one(&mut *connection)
        .await?;
    if existing > 0 {
        return Ok(existing);
    }
    let stamp = NEXT_CONN_STAMP.fetch_add(1, Ordering::Relaxed);
    sqlx::query(&format!("PRAGMA temp.user_version = {stamp}"))
        .execute(&mut *connection)
        .await?;
    Ok(stamp)
}

pub(super) async fn probe_tx_generation(tx: &mut Transaction<'_, Sqlite>) -> Result<(i64, i64)> {
    // Pin the SQLite WAL read snapshot on `main` before querying `PRAGMA data_version`,
    // so both readiness verification and subsequent queries inside `tx` see the exact same snapshot.
    let _pinned: Option<i64> = sqlx::query_scalar("SELECT 1 FROM sqlite_master LIMIT 1")
        .fetch_optional(&mut **tx)
        .await?;
    let conn_stamp = connection_stamp_on(&mut **tx).await?;
    let data_version: i64 = sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&mut **tx)
        .await?;
    Ok((conn_stamp, data_version))
}

pub(super) async fn install(pool: &sqlx::SqlitePool) -> Result<()> {
    sqlx::Executor::execute(pool, sqlx::raw_sql("CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts_v2 USING fts5(memory_id UNINDEXED,title,content,tokenize='unicode61');
        CREATE TABLE IF NOT EXISTS memory_fts_v2_metadata(singleton INTEGER PRIMARY KEY CHECK(singleton=1),lexical_revision INTEGER NOT NULL);
        CREATE TRIGGER IF NOT EXISTS memory_fts_v2_delete AFTER DELETE ON memories BEGIN
            DELETE FROM memory_fts_v2 WHERE memory_id=old.memory_id;
        END;
        CREATE TRIGGER IF NOT EXISTS memory_fts_v2_update AFTER UPDATE ON memories BEGIN
            DELETE FROM memory_fts_v2 WHERE memory_id=old.memory_id;
        END;")).await?;
    // A populated index with missing metadata must be rebuilt before reuse.
    sqlx::query(
        "INSERT OR IGNORE INTO memory_fts_v2_metadata
         SELECT 1, ?1 WHERE NOT EXISTS (SELECT 1 FROM memory_fts_v2)",
    )
    .bind(i64::from(RETRIEVAL_LEXICAL_REVISION))
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn sync(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    title: &str,
    content: &str,
) -> Result<()> {
    sqlx::query("DELETE FROM memory_fts_v2 WHERE memory_id=?1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO memory_fts_v2(memory_id,title,content) VALUES(?1,?2,?3)")
        .bind(id)
        .bind(retrieval_terms(title).join(" "))
        .bind(retrieval_terms(content).join(" "))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub(super) async fn backfill(
    tx: &mut Transaction<'_, Sqlite>,
    limit: usize,
) -> Result<MemoryFtsBackfillStatus> {
    let revision: Option<i64> =
        sqlx::query_scalar("SELECT lexical_revision FROM memory_fts_v2_metadata WHERE singleton=1")
            .fetch_optional(&mut **tx)
            .await?;
    if revision != Some(i64::from(RETRIEVAL_LEXICAL_REVISION)) {
        // A mismatched or missing revision cannot certify the stored terms. Rebuild
        // the projection in pages from the original memory records.
        sqlx::query("DELETE FROM memory_fts_v2")
            .execute(&mut **tx)
            .await?;
        sqlx::query("INSERT INTO memory_fts_v2_metadata VALUES(1,?1) ON CONFLICT(singleton) DO UPDATE SET lexical_revision=excluded.lexical_revision")
            .bind(i64::from(RETRIEVAL_LEXICAL_REVISION))
            .execute(&mut **tx)
            .await?;
    }
    sqlx::query("DELETE FROM memory_fts_v2 WHERE NOT EXISTS(SELECT 1 FROM memories m WHERE m.memory_id=memory_fts_v2.memory_id)")
        .execute(&mut **tx).await?;
    sqlx::query("DELETE FROM memory_fts_v2 WHERE rowid NOT IN(SELECT MIN(rowid) FROM memory_fts_v2 GROUP BY memory_id)")
        .execute(&mut **tx).await?;
    let rows = sqlx::query("SELECT memory_id,title,content FROM memories m WHERE NOT EXISTS(SELECT 1 FROM memory_fts_v2 f WHERE f.memory_id=m.memory_id) ORDER BY memory_id LIMIT ?1")
        .bind(limit.clamp(1,128) as i64).fetch_all(&mut **tx).await?;
    for row in &rows {
        sync(
            tx,
            row.get("memory_id"),
            row.get("title"),
            row.get("content"),
        )
        .await?;
    }

    let mut status = inspect_coverage_on(&mut **tx).await?;
    status.inserted_count = rows.len() as u32;
    Ok(status)
}

async fn inspect_coverage_on(
    connection: &mut sqlx::SqliteConnection,
) -> Result<MemoryFtsBackfillStatus> {
    let row = sqlx::query(
        "SELECT (SELECT COUNT(*) FROM memories) AS total,COUNT(*) AS indexed,
        COUNT(DISTINCT f.memory_id) AS identities,COALESCE(SUM(m.memory_id IS NULL),0) AS orphans,
        (SELECT lexical_revision FROM memory_fts_v2_metadata WHERE singleton=1) AS revision
        FROM memory_fts_v2 f LEFT JOIN memories m ON m.memory_id=f.memory_id",
    )
    .fetch_one(connection)
    .await?;
    let total: i64 = row.get("total");
    let covered: i64 = row.get("identities");
    Ok(MemoryFtsBackfillStatus {
        inserted_count: 0,
        covered_memory_count: u32::try_from(covered).unwrap_or(u32::MAX),
        total_memory_count: u32::try_from(total).unwrap_or(u32::MAX),
        ready: row.get::<Option<i64>, _>("revision") == Some(i64::from(RETRIEVAL_LEXICAL_REVISION))
            && row.get::<i64, _>("indexed") == total
            && covered == total
            && row.get::<i64, _>("orphans") == 0,
    })
}

impl SqliteRuntimeStateStore {
    pub(super) async fn resolve_fts_ready_in_tx(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
    ) -> Result<bool> {
        let (conn_stamp, data_version) = probe_tx_generation(tx).await?;
        if let Some(ready) = self
            .fts_readiness
            .cached_readiness(conn_stamp, data_version)
        {
            return Ok(ready);
        }

        let ready = inspect_coverage_on(&mut **tx).await?.ready;
        self.fts_readiness.publish(conn_stamp, data_version, ready);
        Ok(ready)
    }

    pub async fn memory_fts_is_ready(&self) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let ready = self.resolve_fts_ready_in_tx(&mut tx).await?;
        tx.commit().await?;
        Ok(ready)
    }
}
