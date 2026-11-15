//! Separate access database. Acquire the process profile lock before connecting in a service.
use super::{admissions, artifacts, receipts};
use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    Row, Sqlite, SqlitePool, Transaction,
};
use std::{path::Path, sync::Arc, time::Duration};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::mobile_access::AccessStorePort;
#[derive(Clone)]
pub struct SqliteAccessStore {
    pub(super) pool: SqlitePool,
    clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
    epoch: Uuid,
    cursor_key: Arc<Vec<u8>>,
    pub(super) workspace_source_id: String,
}
pub(super) fn stamp(n: OffsetDateTime) -> AccessResult<i64> {
    i64::try_from(n.unix_timestamp_nanos()).map_err(|_| AccessError::invalid_input())
}
pub(super) fn db_error(_: impl std::fmt::Display) -> AccessError {
    AccessError::new("storage_unavailable", 503, true)
}
pub(super) fn owner_key(owner: &OwnerKey) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(owner).expect("owner serialization"))
    )
}
pub(super) fn encode<T: Serialize>(value: &T) -> AccessResult<String> {
    serde_json::to_string(value).map_err(db_error)
}
pub(super) fn decode<T: DeserializeOwned>(raw: &str) -> AccessResult<T> {
    serde_json::from_str(raw).map_err(db_error)
}
pub(super) fn title_valid(title: Option<&str>) -> AccessResult<()> {
    if title.is_some_and(|t| t.chars().count() > 128) {
        Err(AccessError::invalid_input())
    } else {
        Ok(())
    }
}
pub(super) fn text_id(id: &str) -> AccessResult<()> {
    if id.is_empty() || id.len() > 512 {
        Err(AccessError::invalid_input())
    } else {
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    owner: String,
    scope: String,
    kind: Option<String>,
    after: i64,
}
impl SqliteAccessStore {
    pub async fn connect(path: &Path) -> AccessResult<Self> {
        Self::connect_with_clock(path, Arc::new(OffsetDateTime::now_utc)).await
    }
    pub async fn connect_with_clock(
        path: &Path,
        clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
    ) -> AccessResult<Self> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Full)
            .busy_timeout(Duration::from_millis(5000));
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(6))
            .connect_with(options)
            .await
            .map_err(db_error)?;
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(db_error)?;
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        match version {
            0 => {
                sqlx::Executor::execute(&mut *tx, include_str!("migrations/0001_access.sql"))
                    .await
                    .map_err(db_error)?;
            }
            1 | 2 | 3 | 4 => {}
            _ => return Err(AccessError::new("unsupported_access_schema", 503, false)),
        }
        if version < 2 {
            sqlx::Executor::execute(&mut *tx, include_str!("migrations/0002_outputs.sql"))
                .await
                .map_err(db_error)?;
        }
        if version < 3 {
            sqlx::Executor::execute(
                &mut *tx,
                include_str!("migrations/0003_document_exports.sql"),
            )
            .await
            .map_err(db_error)?;
        }
        if version < 4 {
            sqlx::Executor::execute(&mut *tx, include_str!("migrations/0004_team_ownership.sql"))
                .await
                .map_err(db_error)?;
        }
        sqlx::raw_sql(include_str!("team_data_migration.sql")).execute(&mut *tx).await.map_err(db_error)?;
        let key = [
            Uuid::new_v4().as_bytes().as_slice(),
            Uuid::new_v4().as_bytes().as_slice(),
        ]
        .concat();
        sqlx::query("INSERT OR IGNORE INTO access_metadata(key,value) VALUES('cursor_key',?)")
            .bind(key)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let key: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM access_metadata WHERE key='cursor_key'")
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        if key.len() != 32 {
            return Err(db_error("invalid cursor key"));
        }
        sqlx::query("INSERT OR IGNORE INTO access_metadata(key,value) VALUES('workspace_migration_source',?)")
            .bind(Uuid::new_v4().to_string().into_bytes()).execute(&mut *tx).await.map_err(db_error)?;
        let workspace_source: Vec<u8> = sqlx::query_scalar(
            "SELECT value FROM access_metadata WHERE key='workspace_migration_source'",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        let workspace_source_id =
            Uuid::parse_str(std::str::from_utf8(&workspace_source).map_err(db_error)?)
                .map_err(db_error)?
                .to_string();
        tx.commit().await.map_err(db_error)?;
        Ok(Self {
            pool,
            clock,
            epoch: Uuid::new_v4(),
            cursor_key: Arc::new(key),
            workspace_source_id,
        })
    }
    /// Process lifecycle only: includes retained uncertainty, never dispatches work.
    pub async fn blocked_admissions(
        &self,
        owner: &OwnerKey,
    ) -> AccessResult<Vec<MessageAdmission>> {
        let rows=sqlx::query("SELECT body FROM message_admissions WHERE owner=? AND execution_blocked=1 ORDER BY seq")
            .bind(owner_key(owner)).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(|r| decode(r.get("body"))).collect()
    }
    pub async fn recover_previous_epochs(&self, owner: &OwnerKey) -> AccessResult<usize> {
        let epochs: std::collections::HashSet<_> = self
            .blocked_admissions(owner)
            .await?
            .into_iter()
            .map(|r| r.owner_epoch)
            .filter(|e| *e != self.epoch())
            .collect();
        let mut recovered = 0;
        for epoch in epochs {
            recovered += self.recover_unfinished(owner, epoch, self.now()).await?;
        }
        Ok(recovered)
    }
    pub async fn interrupt_current_epoch(&self, owner: &OwnerKey) -> AccessResult<usize> {
        admissions::interrupt_current(self, owner).await
    }
    pub fn epoch(&self) -> Uuid {
        self.epoch
    }
    pub async fn close(&self) {
        self.pool.close().await;
    }
    pub(super) fn now(&self) -> OffsetDateTime {
        (self.clock)()
    }
    pub(super) async fn transaction(&self) -> AccessResult<Transaction<'static, Sqlite>> {
        self.pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(db_error)
    }
    fn cursor(
        &self,
        owner: &OwnerKey,
        scope: &str,
        kind: Option<&str>,
        after: i64,
    ) -> AccessResult<String> {
        let raw = encode(&Cursor {
            owner: owner_key(owner),
            scope: scope.into(),
            kind: kind.map(str::to_owned),
            after,
        })?;
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.cursor_key).map_err(db_error)?;
        mac.update(raw.as_bytes());
        Ok(format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(raw),
            URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
        ))
    }
    pub(super) fn after(&self, owner: &OwnerKey, scope: &str, q: &PageQuery) -> AccessResult<i64> {
        PageQuery::new(q.limit, q.cursor.clone(), q.kind.clone())?;
        let Some(raw) = q.cursor.as_ref() else {
            return Ok(i64::MAX);
        };
        let invalid = AccessError::invalid_input;
        let (payload, signature) = raw.split_once('.').ok_or_else(invalid)?;
        let payload = URL_SAFE_NO_PAD.decode(payload).map_err(|_| invalid())?;
        let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| invalid())?;
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.cursor_key).map_err(|_| invalid())?;
        mac.update(&payload);
        mac.verify_slice(&signature).map_err(|_| invalid())?;
        let c: Cursor = serde_json::from_slice(&payload).map_err(|_| invalid())?;
        if c.owner != owner_key(owner) || c.scope != scope || c.kind != q.kind || c.after <= 0 {
            return Err(invalid());
        }
        Ok(c.after)
    }
    pub(super) fn page<T: DeserializeOwned>(
        &self,
        owner: &OwnerKey,
        scope: &str,
        q: &PageQuery,
        mut rows: Vec<sqlx::sqlite::SqliteRow>,
    ) -> AccessResult<Page<T>> {
        let more = rows.len() > q.limit;
        if more {
            rows.pop();
        }
        let next = if more {
            rows.last()
                .map(|r| self.cursor(owner, scope, q.kind.as_deref(), r.get("seq")))
                .transpose()?
        } else {
            None
        };
        let items = rows
            .iter()
            .map(|r| decode(r.get::<&str, _>("body")))
            .collect::<AccessResult<_>>()?;
        Ok(Page {
            items,
            next_cursor: next,
        })
    }
}
#[async_trait]
impl AccessStorePort for SqliteAccessStore {
    async fn list_history_records(
        &self,
        o: &OwnerKey,
        id: &str,
        q: &PageQuery,
    ) -> AccessResult<Page<StoredMessageRecord>> {
        admissions::history(self, o, id, q).await
    }

    async fn commit_receipt(
        &self,
        o: &OwnerKey,
        b: &ToolBinding,
        r: &str,
        d: &str,
        v: &VerifiedToolResult,
    ) -> AccessResult<Receipt> {
        receipts::commit(self, o, b, r, d, v).await
    }
    async fn get_receipt(
        &self,
        o: &OwnerKey,
        id: &str,
        n: OffsetDateTime,
    ) -> AccessResult<Option<Receipt>> {
        receipts::get(self, o, id, n).await
    }
    async fn find_receipt(
        &self,
        o: &OwnerKey,
        b: &str,
        r: &str,
        d: &str,
        n: OffsetDateTime,
    ) -> AccessResult<Option<Receipt>> {
        receipts::find(self, o, b, r, d, n).await
    }
    async fn save_artifact(
        &self,
        o: &OwnerKey,
        id: &str,
        t: Option<&str>,
        n: OffsetDateTime,
    ) -> AccessResult<ArtifactSaveOutcome> {
        artifacts::save(self, o, id, t, n).await
    }
    async fn get_artifact(&self, o: &OwnerKey, id: &str) -> AccessResult<Option<Artifact>> {
        artifacts::get(self, o, id).await
    }
    async fn list_artifacts(&self, o: &OwnerKey, q: &PageQuery) -> AccessResult<Page<Artifact>> {
        artifacts::list(self, o, q).await
    }
    async fn bind_session(
        &self,
        o: &OwnerKey,
        id: &str,
        t: Option<&str>,
    ) -> AccessResult<OwnedSession> {
        admissions::bind(self, o, id, t).await
    }
    async fn get_owned_session(
        &self,
        o: &OwnerKey,
        id: &str,
    ) -> AccessResult<Option<OwnedSession>> {
        admissions::session(self, o, id).await
    }
    async fn list_owned_sessions(
        &self,
        o: &OwnerKey,
        q: &PageQuery,
    ) -> AccessResult<Page<OwnedSession>> {
        admissions::sessions(self, o, q).await
    }
    async fn claim_message(
        &self,
        o: &OwnerKey,
        id: &str,
        c: &MessageCommand,
        d: &str,
        t: &str,
    ) -> AccessResult<AdmissionClaim> {
        admissions::claim(self, o, id, c, d, t).await
    }
    async fn get_admission(
        &self,
        o: &OwnerKey,
        id: &str,
        t: &str,
    ) -> AccessResult<Option<MessageAdmission>> {
        admissions::get(self, o, id, t).await
    }
    async fn list_admissions(
        &self,
        o: &OwnerKey,
        id: &str,
        q: &PageQuery,
    ) -> AccessResult<Page<MessageAdmission>> {
        admissions::list(self, o, id, q).await
    }
    async fn compare_and_set_turn(
        &self,
        o: &OwnerKey,
        t: &str,
        r: u64,
        u: &TurnUpdate,
    ) -> AccessResult<MessageAdmission> {
        admissions::cas(self, o, t, r, u).await
    }
    async fn recover_unfinished(
        &self,
        o: &OwnerKey,
        e: Uuid,
        n: OffsetDateTime,
    ) -> AccessResult<usize> {
        admissions::recover(self, o, e, n).await
    }
    async fn confirm_stopped(
        &self,
        o: &OwnerKey,
        t: &str,
        r: &str,
    ) -> AccessResult<MessageAdmission> {
        admissions::confirm(self, o, t, r).await
    }
    async fn cleanup_expired(
        &self,
        o: &OwnerKey,
        n: OffsetDateTime,
        l: usize,
    ) -> AccessResult<usize> {
        receipts::cleanup(self, o, n, l).await
    }
}
