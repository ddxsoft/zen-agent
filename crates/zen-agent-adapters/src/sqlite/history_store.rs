use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::*;
use zen_agent_ports::HistoryStorePort;

#[async_trait]
impl HistoryStorePort for SqliteRuntimeStateStore {
    async fn index_ready(&self) -> Result<bool> {
        if !self.fts_recall_enabled {
            return Ok(false);
        }
        if sqlx::query("SELECT rowid FROM history_messages_fts_v2 LIMIT 0")
            .fetch_all(&self.pool)
            .await
            .is_err()
        {
            return Ok(false);
        }
        let ready:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM history_index_metadata m JOIN history_projection_state p ON p.generation=m.active_generation WHERE m.singleton=1 AND p.last_queue_seq>=p.target_queue_seq)").fetch_one(&self.pool).await?;
        Ok(ready)
    }
    async fn verify_read_sources(
        &self,
        scope: &HistoryAccessScope,
        sources: &[HistorySourceContent],
    ) -> Result<()> {
        super::history_search::validate_scope(scope)?;
        ensure!(
            !sources.is_empty() && sources.len() <= 21,
            "history.source_page_budget"
        );
        ensure!(
            sources
                .iter()
                .all(|s| s.payload_json.len() <= HISTORY_SOURCE_BYTES)
                && sources.iter().map(|s| s.payload_json.len()).sum::<usize>()
                    <= HISTORY_SOURCE_PAGE_BYTES,
            "history.source_page_budget"
        );
        let mut tx = self.pool.begin().await?;
        for source in sources {
            let anchor = &source.anchor;
            ensure!(
                scope.allowed_session_ids.contains(&anchor.session_id),
                "history.access_denied"
            );
            let allowed =
                super::history_search::session_authorized(&mut tx, scope, &anchor.session_id)
                    .await?;
            ensure!(allowed, "history.access_denied");
            // Byte equality against the original event is stronger than a
            // cache digest. Payloads are compared inside SQLite, not fetched a
            // second time into the App's per-page source materialization budget.
            let unchanged: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runtime_events WHERE event_id=? AND session_id=? AND sequence_no=? AND event_kind=? AND recorded_at=? AND CAST(payload_json AS BLOB)=CAST(? AS BLOB))")
                .bind(anchor.event_id.0.to_string()).bind(anchor.session_id.0.to_string()).bind(anchor.sequence_no)
                .bind(&source.event_kind).bind(&source.recorded_at).bind(&source.payload_json).fetch_one(&mut *tx).await?;
            ensure!(unchanged, "history.source_changed");
        }
        tx.commit().await?;
        Ok(())
    }
    async fn verify_anchors(
        &self,
        scope: &HistoryAccessScope,
        anchors: &[HistoryAnchor],
    ) -> Result<()> {
        ensure!(anchors.len() <= 20, "history.source_page_budget");
        // The initial search consumes the other half of its authority budget.
        verify_history_anchors(self, scope, anchors, HISTORY_SOURCE_PAGE_BYTES / 2).await
    }
    async fn verify_read_anchors(
        &self,
        scope: &HistoryAccessScope,
        anchors: &[HistoryAnchor],
    ) -> Result<()> {
        ensure!(
            (1..=21).contains(&anchors.len()),
            "history.source_page_budget"
        );
        // A saved read has only anchors. Its one verification pass can consume
        // the same full source budget as the original read, including neighbors.
        verify_history_anchors(self, scope, anchors, 0).await
    }
    async fn request_reindex(&self, desired_nonce: u64) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        // Obtain the write lock before reading metadata: concurrent requests for
        // the same nonce must not reset a build already in progress.
        sqlx::query("INSERT OR IGNORE INTO history_index_metadata(singleton,desired_nonce,lexical_revision) VALUES(1,'uninitialized',2)")
            .execute(&mut *tx).await?;
        let old: String = sqlx::query_scalar(
            "SELECT desired_nonce FROM history_index_metadata WHERE singleton=1",
        )
        .fetch_one(&mut *tx)
        .await?;
        if old != desired_nonce.to_string() {
            let generation = Uuid::new_v4().to_string();
            let target: i64 =
                sqlx::query_scalar("SELECT COALESCE(MAX(queue_seq),0) FROM history_event_queue")
                    .fetch_one(&mut *tx)
                    .await?;
            sqlx::query("INSERT INTO history_projection_state(generation,desired_nonce,target_queue_seq) VALUES(?1,?2,?3)")
                .bind(&generation).bind(desired_nonce.to_string()).bind(target).execute(&mut *tx).await?;
            sqlx::query("UPDATE history_index_metadata SET desired_nonce=?1,building_generation=?2 WHERE singleton=1")
                .bind(desired_nonce.to_string()).bind(generation).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn project_page(&self, limit: u16) -> Result<HistoryProjectionProgress> {
        ensure!(
            (1..=100).contains(&limit),
            "history.invalid_projection_limit"
        );
        let initialized: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM history_index_metadata WHERE singleton=1)",
        )
        .fetch_one(&self.pool)
        .await?;
        if !initialized {
            self.request_reindex(0).await?;
        }
        let mut tx = self.pool.begin().await?;
        // Serialize writers before selecting a checkpoint. The payload read and
        // projection/checkpoint/FTS writes share this exact source snapshot.
        sqlx::query(
            "UPDATE history_index_metadata SET lexical_revision=lexical_revision WHERE singleton=1",
        )
        .execute(&mut *tx)
        .await?;
        let meta = sqlx::query("SELECT COALESCE(building_generation,active_generation) AS generation FROM history_index_metadata WHERE singleton=1")
            .fetch_one(&mut *tx).await?;
        let generation: String = meta.try_get("generation")?;
        let last: i64 = sqlx::query_scalar(
            "SELECT last_queue_seq FROM history_projection_state WHERE generation=?",
        )
        .bind(&generation)
        .fetch_one(&mut *tx)
        .await?;
        let source_watermark: i64 =
            sqlx::query_scalar("SELECT COALESCE(MAX(queue_seq),0) FROM history_event_queue")
                .fetch_one(&mut *tx)
                .await?;
        let rows = sqlx::query("SELECT q.queue_seq,q.event_id,length(CAST(r.payload_json AS BLOB)) AS bytes FROM history_event_queue q LEFT JOIN runtime_events r ON r.event_id=q.event_id WHERE q.queue_seq>?1 ORDER BY q.queue_seq LIMIT ?2")
            .bind(last).bind(i64::from(limit)).fetch_all(&mut *tx).await?;
        let mut progress = HistoryProjectionProgress::default();
        let mut materialized = 0usize;
        let mut through = last;
        for metadata in rows {
            let event_id: String = metadata.try_get("event_id")?;
            let length: Option<i64> = metadata.try_get("bytes")?;
            let length = length.and_then(|n| usize::try_from(n).ok());
            if length.is_some_and(|n| {
                n <= HISTORY_SOURCE_BYTES && materialized + n > HISTORY_SOURCE_PAGE_BYTES
            }) {
                break;
            }
            let mut reason = "history.source_unavailable";
            let visible = if let Some(length) = length.filter(|n| *n <= HISTORY_SOURCE_BYTES) {
                materialized += length;
                let row = sqlx::query("SELECT event_id,session_id,sequence_no,event_kind,payload_json,recorded_at FROM runtime_events WHERE event_id=?")
                    .bind(&event_id).fetch_one(&mut *tx).await?;
                match visible_message(&row) {
                    Ok(message) => Some(message),
                    Err(code) => {
                        reason = code;
                        None
                    }
                }
            } else {
                None
            };
            if let Some(message) = visible {
                sqlx::query("INSERT INTO history_messages(generation,event_id,message_id,session_id,sequence_no,role,recorded_at,source_digest,source_bytes,body,terms,provenance,lineage) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,'unknown')")
                    .bind(&generation).bind(&event_id).bind(format!("history:{event_id}"))
                    .bind(message.session_id).bind(message.sequence_no).bind(message.role)
                    .bind(message.recorded_at).bind(message.source_digest).bind(message.body.len() as i64)
                    .bind(&message.body).bind(retrieval_terms(&message.body).join(" "))
                    .bind(if message.has_turn { "recorded_turn" } else { "unknown_turn" })
                    .execute(&mut *tx).await?;
                progress.indexed += 1;
            } else {
                sqlx::query("INSERT INTO history_projection_outcomes(generation,event_id,reason) VALUES(?1,?2,?3)")
                    .bind(&generation).bind(&event_id).bind(reason).execute(&mut *tx).await?;
                progress.skipped += 1;
            }
            progress.scanned += 1;
            through = metadata.try_get("queue_seq")?;
        }
        sqlx::query("UPDATE history_projection_state SET last_queue_seq=?1,indexed=indexed+?2,skipped=skipped+?3 WHERE generation=?4 AND last_queue_seq=?5")
            .bind(through).bind(i64::from(progress.indexed)).bind(i64::from(progress.skipped))
            .bind(&generation).bind(last).execute(&mut *tx).await?;
        // A replacement can become active only when every event through its
        // captured build water mark is accounted for, including poison skips.
        sqlx::query("UPDATE history_index_metadata SET active_generation=?1,building_generation=NULL WHERE singleton=1 AND building_generation=?1 AND EXISTS(SELECT 1 FROM history_projection_state WHERE generation=?1 AND last_queue_seq>=target_queue_seq)")
            .bind(&generation).execute(&mut *tx).await?;
        progress.has_more = through < source_watermark;
        // Retired generations never authorize reads. Reclaim a bounded number
        // per pass, including when the worker has caught up with new events.
        let retired="generation NOT IN (SELECT active_generation FROM history_index_metadata WHERE active_generation IS NOT NULL UNION SELECT building_generation FROM history_index_metadata WHERE building_generation IS NOT NULL)";
        sqlx::query(&format!("DELETE FROM history_messages WHERE id IN (SELECT id FROM history_messages WHERE {retired} LIMIT 100)")).execute(&mut *tx).await?;
        sqlx::query(&format!("DELETE FROM history_projection_outcomes WHERE rowid IN (SELECT rowid FROM history_projection_outcomes WHERE {retired} LIMIT 100)")).execute(&mut *tx).await?;
        sqlx::query(&format!("DELETE FROM history_projection_state WHERE generation IN (SELECT generation FROM history_projection_state WHERE {retired} AND NOT EXISTS(SELECT 1 FROM history_messages m WHERE m.generation=history_projection_state.generation) AND NOT EXISTS(SELECT 1 FROM history_projection_outcomes o WHERE o.generation=history_projection_state.generation) LIMIT 100)")).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(progress)
    }

    async fn search(
        &self,
        scope: &HistoryAccessScope,
        query: &HistorySearch,
    ) -> Result<HistorySearchPage> {
        super::history_search::search(self, scope, query).await
    }
    async fn read_anchor(
        &self,
        scope: &HistoryAccessScope,
        anchor: &HistoryAnchor,
        before: u8,
        after: u8,
        cursor: Option<&str>,
    ) -> Result<HistoryReadPage> {
        super::history_read::read(self, scope, anchor, before, after, cursor).await
    }
}

async fn verify_history_anchors(
    store: &SqliteRuntimeStateStore,
    scope: &HistoryAccessScope,
    anchors: &[HistoryAnchor],
    mut materialized: usize,
) -> Result<()> {
    super::history_search::validate_scope(scope)?;
    let mut tx = store.pool.begin().await?;
    for anchor in anchors {
        ensure!(
            scope.allowed_session_ids.contains(&anchor.session_id),
            "history.access_denied"
        );
        let allowed =
            super::history_search::session_authorized(&mut tx, scope, &anchor.session_id).await?;
        ensure!(allowed, "history.access_denied");
        super::history_search::verified_source(&mut tx, anchor, &mut materialized)
            .await
            .map_err(|_| anyhow::anyhow!("history.source_changed"))?;
    }
    tx.commit().await?;
    Ok(())
}

pub(super) struct VisibleMessage {
    pub event_kind: String,
    pub payload_json: String,
    pub session_id: String,
    pub sequence_no: i64,
    pub role: &'static str,
    pub recorded_at: String,
    pub source_digest: String,
    pub body: String,
    pub has_turn: bool,
}

pub(super) fn visible_message(
    row: &sqlx::sqlite::SqliteRow,
) -> std::result::Result<VisibleMessage, &'static str> {
    let parse = || -> Result<VisibleMessage> {
        let kind: String = row.try_get("event_kind")?;
        let payload: String = row.try_get("payload_json")?;
        let (role, body, turn) = match kind.as_str() {
            "UserPromptSubmitted" => {
                let p: UserPromptSubmittedPayload = serde_json::from_str(&payload)?;
                ("user", p.prompt_text, p.turn_id)
            }
            "AssistantTurnCompleted" => {
                let p: AssistantTurnCompletedPayload = serde_json::from_str(&payload)?;
                ("assistant", p.assistant_text, p.turn_id)
            }
            _ => anyhow::bail!("not visible"),
        };
        let mut hash = Sha256::new();
        // Bind the entire authoritative event, not just a mutable derived body.
        for name in [
            "event_id",
            "session_id",
            "event_kind",
            "payload_json",
            "recorded_at",
        ] {
            let value: String = row.try_get(name)?;
            hash.update((value.len() as u64).to_be_bytes());
            hash.update(value.as_bytes());
        }
        let sequence_no: i64 = row.try_get("sequence_no")?;
        hash.update(sequence_no.to_be_bytes());
        let recorded_at: String = row.try_get("recorded_at")?;
        super::session_store::parse_timestamp(&recorded_at)?;
        Ok(VisibleMessage {
            event_kind: kind,
            payload_json: payload,
            session_id: row.try_get("session_id")?,
            sequence_no,
            role,
            recorded_at,
            source_digest: format!("{:x}", hash.finalize()),
            body,
            has_turn: Uuid::parse_str(&turn).is_ok_and(|id| !id.is_nil()),
        })
    };
    let message = parse().map_err(|_| "history.invalid_payload")?;
    let lower = message.body.to_ascii_lowercase();
    if [
        "sk-",
        "api_key",
        "api-key",
        "token=",
        "secret=",
        "bearer ",
        "-----begin private key",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return Err("history.sensitive_source");
    }
    if message.body.trim().is_empty() {
        return Err("history.empty_source");
    }
    Ok(message)
}
