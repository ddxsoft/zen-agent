use anyhow::Result;
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::{path::Path, time::Duration};
use time::OffsetDateTime;
use zen_agent_domain::{UserId, WebPageSource, WebSearchItem, WorkspaceId};

const MAX_ENTRY_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebCacheScope {
    pub workspace_id: WorkspaceId,
    pub owner_id: UserId,
}

// Only the normalized source content is persisted. Usage and request metadata
// are reconstructed by the caller for the current invocation.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum WebCacheValue {
    Search {
        items: Vec<WebSearchItem>,
        filtered_count: usize,
        truncated: bool,
    },
    Extract(WebPageSource),
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct WebCacheStats {
    pub entries: u64,
    pub bytes: u64,
    pub oldest_at: Option<i64>,
    pub newest_at: Option<i64>,
}

#[derive(Clone)]
pub struct SqliteWebResultCache {
    pool: SqlitePool,
    max_bytes: i64,
}

impl SqliteWebResultCache {
    pub async fn open(path: &Path, max_bytes: u64, now: OffsetDateTime) -> Result<Self> {
        anyhow::ensure!(max_bytes > 0 && max_bytes <= 1024 * 1024 * 1024);
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .busy_timeout(Duration::from_millis(250))
            .pragma("secure_delete", "ON");
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_millis(250))
            .connect_with(options)
            .await?;
        sqlx::Executor::execute(&pool, sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS web_cache_generations (
                workspace TEXT NOT NULL, owner TEXT NOT NULL, generation INTEGER NOT NULL,
                PRIMARY KEY (workspace, owner)
             );
             CREATE TABLE IF NOT EXISTS web_cache_entries (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                workspace TEXT NOT NULL, owner TEXT NOT NULL, cache_key TEXT NOT NULL,
                content BLOB NOT NULL, stored_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
                last_used INTEGER NOT NULL,
                UNIQUE (workspace, owner, cache_key)
             );
             CREATE INDEX IF NOT EXISTS web_cache_expiry ON web_cache_entries (expires_at);",
        ))
        .await?;
        let cache = Self {
            pool,
            max_bytes: i64::try_from(max_bytes)?,
        };
        cache.cleanup(now).await?;
        Ok(cache)
    }

    pub async fn lookup(
        &self,
        scope: &WebCacheScope,
        keys: &[String],
        now: OffsetDateTime,
    ) -> Result<(i64, Vec<Option<(WebCacheValue, i64)>>)> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let generation = generation(&mut tx, scope).await?;
        let mut hits = Vec::with_capacity(keys.len());
        for key in keys {
            let entry: Option<(Vec<u8>, i64)> = sqlx::query_as(
                "UPDATE web_cache_entries SET last_used = ?
                 WHERE workspace = ? AND owner = ? AND cache_key = ? AND expires_at > ?
                 RETURNING content, stored_at",
            )
            .bind(i64::try_from(now.unix_timestamp_nanos() / 1_000)?)
            .bind(&scope.workspace_id.0)
            .bind(scope.owner_id.0.to_string())
            .bind(key)
            .bind(now.unix_timestamp())
            .fetch_optional(&mut *tx)
            .await?;
            hits.push(
                entry
                    .map(|(body, stored_at)| {
                        serde_json::from_slice(&body).map(|value| (value, stored_at))
                    })
                    .transpose()?,
            );
        }
        tx.commit().await?;
        Ok((generation, hits))
    }

    pub async fn put(
        &self,
        scope: &WebCacheScope,
        expected_generation: i64,
        entries: &[(String, WebCacheValue, u64)],
        now: OffsetDateTime,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if generation(&mut tx, scope).await? != expected_generation {
            return Ok(());
        }
        for (key, value, ttl_secs) in entries {
            if matches!(value, WebCacheValue::Search { items, .. } if items.is_empty()) {
                continue;
            }
            let content = serde_json::to_vec(value)?;
            if content.len() > MAX_ENTRY_BYTES {
                continue;
            }
            let expires_at = now
                .unix_timestamp()
                .checked_add(i64::try_from(*ttl_secs)?)
                .ok_or_else(|| anyhow::anyhow!("web.cache_configuration_invalid"))?;
            sqlx::query(
                "INSERT INTO web_cache_entries
                   (workspace, owner, cache_key, content, stored_at, expires_at, last_used)
                 VALUES (?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (workspace, owner, cache_key) DO UPDATE SET
                   content = excluded.content, stored_at = excluded.stored_at,
                   expires_at = excluded.expires_at, last_used = excluded.last_used",
            )
            .bind(&scope.workspace_id.0)
            .bind(scope.owner_id.0.to_string())
            .bind(key)
            .bind(content)
            .bind(now.unix_timestamp())
            .bind(expires_at)
            .bind(i64::try_from(now.unix_timestamp_nanos() / 1_000)?)
            .execute(&mut *tx)
            .await?;
        }
        trim(&mut tx, self.max_bytes, now).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn cleanup(&self, now: OffsetDateTime) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        trim(&mut tx, self.max_bytes, now).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn stats(&self, scope: &WebCacheScope, now: OffsetDateTime) -> Result<WebCacheStats> {
        let (entries, bytes, oldest_at, newest_at): (i64, i64, _, _) = sqlx::query_as(
            "SELECT count(*), coalesce(sum(length(content)), 0), min(stored_at), max(stored_at)
             FROM web_cache_entries WHERE workspace = ? AND owner = ? AND expires_at > ?",
        )
        .bind(&scope.workspace_id.0)
        .bind(scope.owner_id.0.to_string())
        .bind(now.unix_timestamp())
        .fetch_one(&self.pool)
        .await?;
        Ok(WebCacheStats {
            entries: entries as u64,
            bytes: bytes as u64,
            oldest_at,
            newest_at,
        })
    }

    pub async fn clear(&self, scope: &WebCacheScope) -> Result<u64> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO web_cache_generations (workspace, owner, generation) VALUES (?, ?, 1)
             ON CONFLICT (workspace, owner) DO UPDATE SET generation = generation + 1",
        )
        .bind(&scope.workspace_id.0)
        .bind(scope.owner_id.0.to_string())
        .execute(&mut *tx)
        .await?;
        let removed =
            sqlx::query("DELETE FROM web_cache_entries WHERE workspace = ? AND owner = ?")
                .bind(&scope.workspace_id.0)
                .bind(scope.owner_id.0.to_string())
                .execute(&mut *tx)
                .await?;
        tx.commit().await?;
        Ok(removed.rows_affected())
    }
}

async fn generation(tx: &mut Transaction<'_, Sqlite>, scope: &WebCacheScope) -> Result<i64> {
    let value = sqlx::query_scalar(
        "SELECT generation FROM web_cache_generations WHERE workspace = ? AND owner = ?",
    )
    .bind(&scope.workspace_id.0)
    .bind(scope.owner_id.0.to_string())
    .fetch_optional(&mut **tx)
    .await?;
    Ok(value.unwrap_or(0))
}

async fn trim(tx: &mut Transaction<'_, Sqlite>, max_bytes: i64, now: OffsetDateTime) -> Result<()> {
    sqlx::query("DELETE FROM web_cache_entries WHERE expires_at <= ?")
        .bind(now.unix_timestamp())
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "DELETE FROM web_cache_entries WHERE sequence IN (
           SELECT sequence FROM (
             SELECT sequence, sum(length(content)) OVER (ORDER BY last_used DESC, sequence DESC) AS bytes
             FROM web_cache_entries
           ) WHERE bytes > ?
         )",
    )
    .bind(max_bytes)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
