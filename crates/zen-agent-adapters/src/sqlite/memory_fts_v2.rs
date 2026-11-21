use anyhow::Result;
use sqlx::{Row, Sqlite, Transaction};
use std::sync::{
    atomic::{AtomicI64, Ordering},
    Mutex,
};
use zen_agent_domain::{retrieval_terms, RETRIEVAL_LEXICAL_REVISION};

use super::SqliteRuntimeStateStore;

static NEXT_CONN_STAMP: AtomicI64 = AtomicI64::new(1);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FtsReadinessCounters {
    pub full_v2_scans: u64,
    pub full_v1_scans: u64,
    pub fast_v2_hits: u64,
    pub fast_v1_hits: u64,
    pub external_invalidations: u64,
    pub sync_count_scans: u64,
    pub sync_delta_updates: u64,
}

#[derive(Debug, Clone, Copy)]
struct VerifiedGeneration {
    conn_stamp: i64,
    data_version: i64,
    v2_ready: Option<bool>,
    v1_ready: Option<bool>,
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

    pub(crate) fn invalidate(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .verified = None;
    }

    pub(crate) fn check_v2(&self, conn_stamp: i64, data_version: i64) -> Option<bool> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        match guard.verified {
            Some(gen) if gen.conn_stamp == conn_stamp && gen.data_version == data_version => {
                if let Some(ready) = gen.v2_ready {
                    guard.counters.fast_v2_hits += 1;
                    Some(ready)
                } else {
                    None
                }
            }
            Some(_) => {
                guard.verified = None;
                guard.counters.external_invalidations += 1;
                None
            }
            None => None,
        }
    }

    pub(crate) fn check_v1(&self, conn_stamp: i64, data_version: i64) -> Option<bool> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        match guard.verified {
            Some(gen) if gen.conn_stamp == conn_stamp && gen.data_version == data_version => {
                if let Some(ready) = gen.v1_ready {
                    guard.counters.fast_v1_hits += 1;
                    Some(ready)
                } else {
                    None
                }
            }
            Some(_) => {
                guard.verified = None;
                guard.counters.external_invalidations += 1;
                None
            }
            None => None,
        }
    }

    pub(crate) fn is_v1_verified_ready(&self, conn_stamp: i64, data_version: i64) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        match guard.verified {
            Some(gen) if gen.conn_stamp == conn_stamp && gen.data_version == data_version => {
                gen.v1_ready == Some(true)
            }
            Some(_) => {
                guard.verified = None;
                guard.counters.external_invalidations += 1;
                false
            }
            None => false,
        }
    }

    pub(crate) fn publish_v2(&self, conn_stamp: i64, data_version: i64, v2_ready: bool) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        match &mut guard.verified {
            Some(gen) if gen.conn_stamp == conn_stamp && gen.data_version == data_version => {
                gen.v2_ready = Some(v2_ready);
            }
            slot => {
                *slot = Some(VerifiedGeneration {
                    conn_stamp,
                    data_version,
                    v2_ready: Some(v2_ready),
                    v1_ready: None,
                });
            }
        }
    }

    pub(crate) fn publish_v1(&self, conn_stamp: i64, data_version: i64, v1_ready: bool) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        match &mut guard.verified {
            Some(gen) if gen.conn_stamp == conn_stamp && gen.data_version == data_version => {
                gen.v1_ready = Some(v1_ready);
            }
            slot => {
                *slot = Some(VerifiedGeneration {
                    conn_stamp,
                    data_version,
                    v2_ready: None,
                    v1_ready: Some(v1_ready),
                });
            }
        }
    }

    pub(crate) fn publish_both(
        &self,
        conn_stamp: i64,
        data_version: i64,
        v2_ready: bool,
        v1_ready: bool,
    ) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.verified = Some(VerifiedGeneration {
            conn_stamp,
            data_version,
            v2_ready: Some(v2_ready),
            v1_ready: Some(v1_ready),
        });
    }

    pub(crate) fn record_full_v2_scan(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .counters
            .full_v2_scans += 1;
    }

    pub(crate) fn record_full_v1_scan(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .counters
            .full_v1_scans += 1;
    }

    pub(crate) fn record_sync_count_scan(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .counters
            .sync_count_scans += 1;
    }

    pub(crate) fn record_sync_delta_update(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .counters
            .sync_delta_updates += 1;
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

pub(super) async fn probe_tx_generation(
    tx: &mut Transaction<'_, Sqlite>,
) -> Result<(i64, i64)> {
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
    sqlx::raw_sql("CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts_v2 USING fts5(memory_id UNINDEXED,title,content,tokenize='unicode61');
        CREATE TABLE IF NOT EXISTS memory_fts_v2_metadata(singleton INTEGER PRIMARY KEY CHECK(singleton=1),lexical_revision INTEGER NOT NULL);
        INSERT OR IGNORE INTO memory_fts_v2_metadata VALUES(1,2);
        CREATE TRIGGER IF NOT EXISTS memory_fts_v2_delete AFTER DELETE ON memories BEGIN
            DELETE FROM memory_fts_v2 WHERE memory_id=old.memory_id;
        END;
        CREATE TRIGGER IF NOT EXISTS memory_fts_v2_update AFTER UPDATE ON memories BEGIN
            DELETE FROM memory_fts_v2 WHERE memory_id=old.memory_id;
        END;").execute(pool).await?;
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

pub(super) async fn backfill(tx: &mut Transaction<'_, Sqlite>, limit: usize) -> Result<usize> {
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
    Ok(rows.len())
}

pub(super) async fn ready_on(connection: &mut sqlx::SqliteConnection) -> Result<bool> {
    let row = sqlx::query(
        "SELECT (SELECT COUNT(*) FROM memories) AS total,COUNT(*) AS indexed,
        COUNT(DISTINCT f.memory_id) AS identities,COALESCE(SUM(m.memory_id IS NULL),0) AS orphans,
        (SELECT lexical_revision FROM memory_fts_v2_metadata WHERE singleton=1) AS revision
        FROM memory_fts_v2 f LEFT JOIN memories m ON m.memory_id=f.memory_id",
    )
    .fetch_one(connection)
    .await?;
    Ok(
        row.get::<Option<i64>, _>("revision") == Some(i64::from(RETRIEVAL_LEXICAL_REVISION))
            && row.get::<i64, _>("indexed") == row.get::<i64, _>("total")
            && row.get::<i64, _>("identities") == row.get::<i64, _>("total")
            && row.get::<i64, _>("orphans") == 0,
    )
}

pub(super) async fn v1_ready_on(connection: &mut sqlx::SqliteConnection) -> Result<bool> {
    let metadata = sqlx::query(
        "SELECT schema_version, covered_memory_count FROM memory_fts_metadata WHERE singleton = 1",
    )
    .fetch_optional(&mut *connection)
    .await?;
    let Some(metadata) = metadata else {
        return Ok(false);
    };
    let total = sqlx::query("SELECT COUNT(*) AS count FROM memories")
        .fetch_one(&mut *connection)
        .await?
        .get::<i64, _>("count");
    let indexed = sqlx::query(
        "SELECT COUNT(*) AS count, COUNT(DISTINCT f.memory_id) AS distinct_count, COALESCE(SUM(m.memory_id IS NULL), 0) AS orphan_count FROM memory_fts f LEFT JOIN memories m ON m.memory_id = f.memory_id",
    )
    .fetch_one(&mut *connection)
    .await?;
    Ok(metadata.get::<i64, _>("schema_version") == 1
        && metadata.get::<i64, _>("covered_memory_count") == total
        && indexed.get::<i64, _>("count") == total
        && indexed.get::<i64, _>("distinct_count") == total
        && indexed.get::<i64, _>("orphan_count") == 0)
}

impl SqliteRuntimeStateStore {
    pub(super) async fn resolve_v2_ready_in_tx(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        conn_stamp: i64,
        data_version: i64,
    ) -> Result<bool> {
        if let Some(cached) = self.fts_readiness.check_v2(conn_stamp, data_version) {
            return Ok(cached);
        }
        self.fts_readiness.record_full_v2_scan();
        match ready_on(&mut **tx).await {
            Ok(ready) => {
                self.fts_readiness
                    .publish_v2(conn_stamp, data_version, ready);
                Ok(ready)
            }
            Err(err) => {
                self.fts_readiness.invalidate();
                Err(err)
            }
        }
    }

    pub(super) async fn resolve_v1_ready_in_tx(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        conn_stamp: i64,
        data_version: i64,
    ) -> Result<bool> {
        if let Some(cached) = self.fts_readiness.check_v1(conn_stamp, data_version) {
            return Ok(cached);
        }
        self.fts_readiness.record_full_v1_scan();
        match v1_ready_on(&mut **tx).await {
            Ok(ready) => {
                self.fts_readiness
                    .publish_v1(conn_stamp, data_version, ready);
                Ok(ready)
            }
            Err(err) => {
                self.fts_readiness.invalidate();
                Err(err)
            }
        }
    }

    pub async fn memory_lexical_revision(&self) -> Result<u16> {
        let mut tx = self.pool.begin().await?;
        let (conn_stamp, data_version) = probe_tx_generation(&mut tx).await?;
        let ready = self
            .resolve_v2_ready_in_tx(&mut tx, conn_stamp, data_version)
            .await?;
        tx.commit().await?;
        Ok(if ready {
            RETRIEVAL_LEXICAL_REVISION
        } else {
            1
        })
    }
}
