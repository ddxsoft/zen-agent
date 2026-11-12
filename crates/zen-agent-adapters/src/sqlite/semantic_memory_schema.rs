use anyhow::Result;
use sqlx::{Row, SqlitePool};

pub(super) async fn install(pool: &SqlitePool) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let upgraded: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='team_semantic_owner_schema')").fetch_one(&mut *tx).await?;
    if !upgraded {
        for trigger in [
            "semantic_memory_replace",
            "semantic_memory_insert",
            "semantic_memory_delete",
            "semantic_memory_update",
        ] {
            sqlx::query(&format!("DROP TRIGGER IF EXISTS {trigger}"))
                .execute(&mut *tx)
                .await?;
        }
        // Old global generations must never remain active after owner namespaces change.
        let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='semantic_memory_generations')").fetch_one(&mut *tx).await?;
        if exists {
            sqlx::query(
                "UPDATE semantic_memory_generations SET state='OBSOLETE' WHERE state!='OBSOLETE'",
            )
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("CREATE TABLE team_semantic_owner_schema(version INTEGER NOT NULL)")
            .execute(&mut *tx)
            .await?;
    }
    // Executor returns a boxed Send future. RawSql::execute's generic async
    // wrapper loses the connection lifetime bound in a spawned startup future.
    sqlx::Executor::execute(&mut *tx,r#"
CREATE TABLE IF NOT EXISTS semantic_memory_revisions(partition_key TEXT PRIMARY KEY,revision INTEGER NOT NULL CHECK(revision>=0));
CREATE TABLE IF NOT EXISTS semantic_memory_row_revisions(memory_id TEXT PRIMARY KEY,partition_key TEXT NOT NULL,revision INTEGER NOT NULL CHECK(revision>=0));
CREATE TABLE IF NOT EXISTS semantic_memory_changes(partition_key TEXT NOT NULL,revision INTEGER NOT NULL,memory_id TEXT NOT NULL,kind TEXT NOT NULL,PRIMARY KEY(partition_key,revision));
CREATE TABLE IF NOT EXISTS semantic_memory_generations(
 generation TEXT PRIMARY KEY,partition_key TEXT NOT NULL,identity_json TEXT NOT NULL,identity_fingerprint TEXT NOT NULL,
 source_watermark INTEGER NOT NULL,desired_nonce INTEGER NOT NULL,expected_active TEXT,state TEXT NOT NULL CHECK(state IN ('STAGING','ACTIVE','PREVIOUS','OBSOLETE')),
 source_count INTEGER NOT NULL,created_at INTEGER NOT NULL,expected_vector_count INTEGER);
CREATE UNIQUE INDEX IF NOT EXISTS semantic_one_active ON semantic_memory_generations(partition_key) WHERE state='ACTIVE';
CREATE INDEX IF NOT EXISTS semantic_generation_partition ON semantic_memory_generations(partition_key,state);
CREATE TABLE IF NOT EXISTS semantic_memory_sources(
 generation TEXT NOT NULL,memory_id TEXT NOT NULL,source_revision INTEGER NOT NULL,source_digest TEXT,body_bytes INTEGER NOT NULL,payload_bytes INTEGER NOT NULL,
 privacy_excluded INTEGER NOT NULL DEFAULT 0 CHECK(privacy_excluded IN (0,1)),PRIMARY KEY(generation,memory_id),
 FOREIGN KEY(generation) REFERENCES semantic_memory_generations(generation) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS semantic_memory_vectors(
 generation TEXT NOT NULL,memory_id TEXT NOT NULL,chunk_no INTEGER NOT NULL CHECK(chunk_no>=0 AND chunk_no<16),
 source_revision INTEGER NOT NULL,source_digest TEXT NOT NULL,start_byte INTEGER NOT NULL,end_byte INTEGER NOT NULL,dimensions INTEGER NOT NULL,
 vector_f32le BLOB NOT NULL,PRIMARY KEY(generation,memory_id,chunk_no),
 FOREIGN KEY(generation,memory_id) REFERENCES semantic_memory_sources(generation,memory_id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS semantic_memory_read_leases(lease_id TEXT PRIMARY KEY,generation TEXT NOT NULL,expires_at INTEGER NOT NULL,
 FOREIGN KEY(generation) REFERENCES semantic_memory_generations(generation) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS semantic_lease_generation ON semantic_memory_read_leases(generation,expires_at);

INSERT OR IGNORE INTO semantic_memory_row_revisions(memory_id,partition_key,revision)
 SELECT memory_id,(CASE WHEN owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||owner_id||':' END)||(CASE scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||workspace_id END),0 FROM memories WHERE scope IN ('USER','WORKSPACE');
INSERT OR IGNORE INTO semantic_memory_revisions(partition_key,revision) SELECT DISTINCT partition_key,0 FROM semantic_memory_row_revisions;

CREATE TRIGGER IF NOT EXISTS semantic_memory_replace BEFORE INSERT ON memories WHEN EXISTS(SELECT 1 FROM semantic_memory_row_revisions WHERE memory_id=new.memory_id) BEGIN
 UPDATE semantic_memory_revisions SET revision=revision+1 WHERE partition_key=(SELECT partition_key FROM semantic_memory_row_revisions WHERE memory_id=new.memory_id);
 INSERT INTO semantic_memory_changes SELECT p.partition_key,p.revision,new.memory_id,'REPLACE_INVALIDATE' FROM semantic_memory_revisions p JOIN semantic_memory_row_revisions r ON r.partition_key=p.partition_key WHERE r.memory_id=new.memory_id;
 DELETE FROM semantic_memory_row_revisions WHERE memory_id=new.memory_id;
END;

CREATE TRIGGER IF NOT EXISTS semantic_memory_insert AFTER INSERT ON memories WHEN new.scope IN ('USER','WORKSPACE') BEGIN
 INSERT OR IGNORE INTO semantic_memory_revisions VALUES((CASE WHEN new.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||new.owner_id||':' END)||(CASE new.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||new.workspace_id END),0);
 UPDATE semantic_memory_revisions SET revision=revision+1 WHERE partition_key=(CASE WHEN new.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||new.owner_id||':' END)||(CASE new.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||new.workspace_id END);
 INSERT OR REPLACE INTO semantic_memory_row_revisions SELECT new.memory_id,partition_key,revision FROM semantic_memory_revisions WHERE partition_key=(CASE WHEN new.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||new.owner_id||':' END)||(CASE new.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||new.workspace_id END);
 INSERT INTO semantic_memory_changes SELECT partition_key,revision,new.memory_id,'UPSERT' FROM semantic_memory_revisions WHERE partition_key=(CASE WHEN new.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||new.owner_id||':' END)||(CASE new.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||new.workspace_id END);
END;
CREATE TRIGGER IF NOT EXISTS semantic_memory_delete AFTER DELETE ON memories WHEN old.scope IN ('USER','WORKSPACE') BEGIN
 INSERT OR IGNORE INTO semantic_memory_revisions VALUES((CASE WHEN old.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||old.owner_id||':' END)||(CASE old.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||old.workspace_id END),0);
 UPDATE semantic_memory_revisions SET revision=revision+1 WHERE partition_key=(CASE WHEN old.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||old.owner_id||':' END)||(CASE old.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||old.workspace_id END);
 INSERT INTO semantic_memory_changes SELECT partition_key,revision,old.memory_id,'DELETE' FROM semantic_memory_revisions WHERE partition_key=(CASE WHEN old.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||old.owner_id||':' END)||(CASE old.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||old.workspace_id END);
 DELETE FROM semantic_memory_row_revisions WHERE memory_id=old.memory_id;
END;
CREATE TRIGGER IF NOT EXISTS semantic_memory_update AFTER UPDATE ON memories BEGIN
 INSERT OR IGNORE INTO semantic_memory_revisions SELECT (CASE WHEN old.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||old.owner_id||':' END)||(CASE old.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||old.workspace_id END),0 WHERE old.scope IN ('USER','WORKSPACE');
 UPDATE semantic_memory_revisions SET revision=revision+1 WHERE old.scope IN ('USER','WORKSPACE') AND partition_key=(CASE WHEN old.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||old.owner_id||':' END)||(CASE old.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||old.workspace_id END);
 INSERT INTO semantic_memory_changes SELECT partition_key,revision,old.memory_id,'INVALIDATE' FROM semantic_memory_revisions WHERE old.scope IN ('USER','WORKSPACE') AND partition_key=(CASE WHEN old.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||old.owner_id||':' END)||(CASE old.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||old.workspace_id END);
 DELETE FROM semantic_memory_row_revisions WHERE memory_id=old.memory_id;
 INSERT OR IGNORE INTO semantic_memory_revisions SELECT (CASE WHEN new.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||new.owner_id||':' END)||(CASE new.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||new.workspace_id END),0 WHERE new.scope IN ('USER','WORKSPACE');
 UPDATE semantic_memory_revisions SET revision=revision+1 WHERE new.scope IN ('USER','WORKSPACE') AND partition_key=(CASE WHEN new.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||new.owner_id||':' END)||(CASE new.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||new.workspace_id END);
 INSERT OR REPLACE INTO semantic_memory_row_revisions SELECT new.memory_id,partition_key,revision FROM semantic_memory_revisions WHERE new.scope IN ('USER','WORKSPACE') AND partition_key=(CASE WHEN new.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||new.owner_id||':' END)||(CASE new.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||new.workspace_id END);
 INSERT INTO semantic_memory_changes SELECT partition_key,revision,new.memory_id,'UPSERT' FROM semantic_memory_revisions WHERE new.scope IN ('USER','WORKSPACE') AND partition_key=(CASE WHEN new.owner_id='00000000-0000-0000-0000-000000000000' THEN '' ELSE 'OWNER:'||new.owner_id||':' END)||(CASE new.scope WHEN 'USER' THEN 'USER' ELSE 'WORKSPACE:'||new.workspace_id END);
END;
"#).await?;
    let columns = sqlx::query("PRAGMA table_info(semantic_memory_generations)")
        .fetch_all(&mut *tx)
        .await?;
    if !columns
        .iter()
        .any(|row| row.get::<&str, _>("name") == "expected_vector_count")
    {
        sqlx::query(
            "ALTER TABLE semantic_memory_generations ADD COLUMN expected_vector_count INTEGER",
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
