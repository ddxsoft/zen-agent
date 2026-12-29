use anyhow::Result;
use sqlx::{Executor, SqlitePool};

pub(super) async fn apply(pool: &SqlitePool) -> Result<()> {
    // The queue backfill always writes. Reserve the writer before reading the
    // schema so concurrent startup cannot invalidate a deferred read snapshot.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // Explicit rowid aliases keep queue checkpoints and FTS links stable across
    // VACUUM. The queue contains metadata only, never another copy of payloads.
    (&mut *tx)
        .execute(
            r#"
        CREATE TABLE IF NOT EXISTS history_event_queue (
            queue_seq INTEGER PRIMARY KEY AUTOINCREMENT,
            event_id TEXT NOT NULL UNIQUE
        );
        CREATE TRIGGER IF NOT EXISTS history_visible_event_enqueue
        AFTER INSERT ON runtime_events
        WHEN NEW.event_kind IN ('UserPromptSubmitted','AssistantTurnCompleted')
        BEGIN INSERT OR IGNORE INTO history_event_queue(event_id) VALUES(NEW.event_id); END;
        INSERT OR IGNORE INTO history_event_queue(event_id)
            SELECT event_id FROM runtime_events
            WHERE event_kind IN ('UserPromptSubmitted','AssistantTurnCompleted')
            ORDER BY session_id, sequence_no, event_id;
        CREATE TABLE IF NOT EXISTS history_index_metadata (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            active_generation TEXT, building_generation TEXT,
            desired_nonce TEXT NOT NULL,
            lexical_revision INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS history_projection_state (
            generation TEXT PRIMARY KEY, desired_nonce TEXT NOT NULL,
            last_queue_seq INTEGER NOT NULL DEFAULT 0,
            target_queue_seq INTEGER NOT NULL,
            indexed INTEGER NOT NULL DEFAULT 0,
            skipped INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS history_projection_outcomes (
            generation TEXT NOT NULL, event_id TEXT NOT NULL,
            reason TEXT NOT NULL, PRIMARY KEY(generation,event_id)
        );
        CREATE TABLE IF NOT EXISTS history_messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            generation TEXT NOT NULL, event_id TEXT NOT NULL,
            message_id TEXT NOT NULL, session_id TEXT NOT NULL,
            sequence_no INTEGER NOT NULL, role TEXT NOT NULL,
            recorded_at TEXT NOT NULL, source_digest TEXT NOT NULL,
            source_bytes INTEGER NOT NULL, body TEXT NOT NULL,
            terms TEXT NOT NULL, provenance TEXT NOT NULL, lineage TEXT NOT NULL,
            UNIQUE(generation,event_id)
        );
        CREATE INDEX IF NOT EXISTS ix_history_messages_session
            ON history_messages(generation,session_id,sequence_no);
        CREATE VIRTUAL TABLE IF NOT EXISTS history_messages_fts_v2 USING fts5(
            terms, content='history_messages', content_rowid='id', tokenize='unicode61'
        );
        CREATE TRIGGER IF NOT EXISTS history_message_fts_insert AFTER INSERT ON history_messages
        BEGIN INSERT INTO history_messages_fts_v2(rowid,terms) VALUES(NEW.id,NEW.terms); END;
        CREATE TRIGGER IF NOT EXISTS history_message_fts_delete AFTER DELETE ON history_messages
        BEGIN INSERT INTO history_messages_fts_v2(history_messages_fts_v2,rowid,terms)
            VALUES('delete',OLD.id,OLD.terms); END;
    "#,
        )
        .await?;
    use sqlx::Row;
    let columns = sqlx::query("PRAGMA table_info(history_messages)")
        .fetch_all(&mut *tx)
        .await?;
    if !columns
        .iter()
        .any(|r| r.get::<&str, _>("name") == "owner_id")
    {
        sqlx::query("ALTER TABLE history_messages ADD COLUMN owner_id TEXT")
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE history_messages SET owner_id=(SELECT s.owner_id FROM sessions s WHERE s.session_id=history_messages.session_id)").execute(&mut *tx).await?;
    }
    sqlx::Executor::execute(&mut *tx,"CREATE INDEX IF NOT EXISTS history_messages_owner ON history_messages(owner_id,generation,session_id,sequence_no); CREATE TRIGGER IF NOT EXISTS history_message_owner_insert AFTER INSERT ON history_messages BEGIN UPDATE history_messages SET owner_id=(SELECT s.owner_id FROM sessions s WHERE s.session_id=NEW.session_id) WHERE id=NEW.id; END;").await?;
    tx.commit().await?;
    Ok(())
}
