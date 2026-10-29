use anyhow::Result;
use sqlx::{Row, Sqlite, Transaction};
use zen_agent_domain::{retrieval_terms, RETRIEVAL_LEXICAL_REVISION};

use super::SqliteRuntimeStateStore;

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

impl SqliteRuntimeStateStore {
    pub async fn memory_lexical_revision(&self) -> Result<u16> {
        let mut connection = self.pool.acquire().await?;
        Ok(if ready_on(&mut connection).await? {
            RETRIEVAL_LEXICAL_REVISION
        } else {
            1
        })
    }
}
