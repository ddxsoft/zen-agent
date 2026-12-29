use anyhow::Result;
use sqlx::{Executor, SqlitePool};

pub(super) async fn apply(pool: &SqlitePool) -> Result<()> {
    // Reserve the writer before checking the schema and seeding retention rows.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    (&mut *tx).execute(r#"
        CREATE TABLE IF NOT EXISTS knowledge_feedback_retention (
            scope TEXT PRIMARY KEY, retention_days INTEGER NOT NULL DEFAULT 30 CHECK(retention_days BETWEEN 1 AND 30),
            dropped_count INTEGER NOT NULL DEFAULT 0 CHECK(dropped_count>=0),
            row_count INTEGER NOT NULL DEFAULT 0 CHECK(row_count>=0)
        );
        INSERT OR IGNORE INTO knowledge_feedback_retention(scope) VALUES('');
        CREATE TABLE IF NOT EXISTS knowledge_search_runs (
            search_id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, session_id TEXT NOT NULL,
            task_id TEXT NOT NULL, turn_id TEXT NOT NULL, authorization_digest TEXT NOT NULL,
            policy_revision TEXT NOT NULL, tool_call_id TEXT NOT NULL,
            result_count INTEGER NOT NULL CHECK(result_count BETWEEN 0 AND 50),
            reason_code TEXT, failed INTEGER NOT NULL CHECK(failed IN (0,1)),
            recorded_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
            UNIQUE(workspace_id,session_id,task_id,turn_id,tool_call_id)
        );
        CREATE INDEX IF NOT EXISTS ix_knowledge_search_window ON knowledge_search_runs(workspace_id,recorded_at);
        CREATE TABLE IF NOT EXISTS knowledge_source_bindings (
            search_id TEXT NOT NULL REFERENCES knowledge_search_runs(search_id),
            source_id TEXT NOT NULL, content_version TEXT NOT NULL,
            recorded_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
            PRIMARY KEY(search_id,source_id,content_version)
        );
        CREATE TABLE IF NOT EXISTS knowledge_use_events (
            event_id TEXT PRIMARY KEY, dedup_key TEXT NOT NULL UNIQUE, fingerprint TEXT NOT NULL,
            search_id TEXT NOT NULL REFERENCES knowledge_search_runs(search_id),
            source_id TEXT, content_version TEXT, kind TEXT NOT NULL CHECK(kind IN ('SearchCompleted','FetchSucceeded','FetchFailed','ConsumedByModel','CitedInFinal')),
            tool_call_id TEXT NOT NULL, model_request_id TEXT, completion_event_id TEXT,
            result_count INTEGER, reason_code TEXT,
            recorded_at INTEGER NOT NULL, expires_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS ix_knowledge_use_search ON knowledge_use_events(search_id,source_id,content_version,kind,model_request_id);
        CREATE TABLE IF NOT EXISTS knowledge_feedback (
            feedback_id TEXT PRIMARY KEY, idempotency_key TEXT NOT NULL UNIQUE, fingerprint TEXT NOT NULL,
            search_id TEXT NOT NULL REFERENCES knowledge_search_runs(search_id), request_id TEXT NOT NULL,
            source_id TEXT, content_version TEXT,
            origin TEXT NOT NULL CHECK(origin IN ('AgentObservation','UserFeedback')),
            label TEXT NOT NULL CHECK(label IN ('useful','not-useful','incorrect','outdated')),
            recorded_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
            FOREIGN KEY(search_id,source_id,content_version) REFERENCES knowledge_source_bindings(search_id,source_id,content_version),
            CHECK((source_id IS NULL AND content_version IS NULL) OR source_id IS NOT NULL),
            CHECK(label NOT IN ('incorrect','outdated') OR (source_id IS NOT NULL AND content_version IS NOT NULL AND content_version<>''))
        );
        CREATE INDEX IF NOT EXISTS ix_knowledge_feedback_search ON knowledge_feedback(search_id,source_id,content_version,recorded_at);
    "#).await?;
    // Include search/binding bookkeeping and workspace counters in the profile
    // cap, rather than limiting just one of the diagnostic event tables.
    for table in [
        "knowledge_search_runs",
        "knowledge_source_bindings",
        "knowledge_use_events",
        "knowledge_feedback",
        "knowledge_feedback_retention",
    ] {
        let when = if table == "knowledge_feedback_retention" {
            "WHEN NEW.scope<>''"
        } else {
            ""
        };
        let deleted = if table == "knowledge_feedback_retention" {
            "WHEN OLD.scope<>''"
        } else {
            ""
        };
        let ddl = format!(
            r#"
            CREATE TRIGGER IF NOT EXISTS {table}_capacity BEFORE INSERT ON {table} {when}
            BEGIN SELECT CASE WHEN (SELECT row_count FROM knowledge_feedback_retention WHERE scope='')>=100000 THEN RAISE(ABORT,'knowledge.feedback_capacity_exceeded') END; END;
            CREATE TRIGGER IF NOT EXISTS {table}_count_insert AFTER INSERT ON {table} {when}
            BEGIN UPDATE knowledge_feedback_retention SET row_count=row_count+1 WHERE scope=''; END;
            CREATE TRIGGER IF NOT EXISTS {table}_count_delete AFTER DELETE ON {table} {deleted}
            BEGIN UPDATE knowledge_feedback_retention SET row_count=row_count-1 WHERE scope=''; END;
        "#
        );
        (&mut *tx).execute(ddl.as_str()).await?;
    }
    for table in [
        "knowledge_search_runs",
        "knowledge_source_bindings",
        "knowledge_use_events",
        "knowledge_feedback",
    ] {
        (&mut *tx)
            .execute(
                format!("CREATE INDEX IF NOT EXISTS ix_{table}_expiry ON {table}(expires_at)")
                    .as_str(),
            )
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
