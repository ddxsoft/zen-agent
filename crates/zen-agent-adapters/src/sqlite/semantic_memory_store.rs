use super::{
    memory_store::map_memory_row, semantic_memory_read as read, semantic_memory_stage as stage,
    SqliteRuntimeStateStore,
};
use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use sqlx::{Row, SqliteConnection, SqlitePool};
use zen_agent_domain::*;
use zen_agent_ports::SemanticMemoryStorePort;

pub(super) async fn watermark(conn: &mut SqliteConnection, partition: &str) -> Result<u64> {
    let n:i64=sqlx::query_scalar("SELECT COALESCE((SELECT revision FROM semantic_memory_revisions WHERE partition_key=?1),0)").bind(partition).fetch_one(conn).await?;
    Ok(n.try_into()?)
}
pub(super) async fn check_build(
    conn: &mut SqliteConnection,
    build: &SemanticBuild,
    staging: bool,
) -> Result<sqlx::sqlite::SqliteRow> {
    build.identity.validate()?;
    build.partition.validate()?;
    let row = sqlx::query("SELECT * FROM semantic_memory_generations WHERE generation=?1")
        .bind(&build.generation)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| anyhow!("semantic.generation_missing"))?;
    ensure!(
        row.get::<String, _>("partition_key") == build.partition.key
            && row.get::<String, _>("identity_fingerprint") == build.identity.fingerprint()
            && row.get::<i64, _>("source_watermark") as u64 == build.source_watermark
            && row.get::<i64, _>("desired_nonce") as u64 == build.desired_nonce,
        "semantic.generation_identity_mismatch"
    );
    if staging {
        ensure!(
            row.get::<String, _>("state") == "STAGING",
            "semantic.generation_not_staging"
        );
    }
    Ok(row)
}
pub(super) fn page_limit(limit: u16) -> Result<i64> {
    ensure!((1..=128).contains(&limit), "semantic.page_limit_invalid");
    Ok(i64::from(limit))
}
pub(super) fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

#[async_trait]
impl SemanticMemoryStorePort for SqliteRuntimeStateStore {
    async fn begin_build(
        &self,
        partition: &SemanticPartition,
        identity: &EmbeddingIdentity,
        desired_nonce: u64,
    ) -> Result<SemanticBuild> {
        identity.validate()?;
        partition.validate()?;
        let nonce: i64 = desired_nonce.try_into()?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let source_watermark = watermark(&mut tx, &partition.key).await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM semantic_memory_row_revisions WHERE partition_key=?1",
        )
        .bind(&partition.key)
        .fetch_one(&mut *tx)
        .await?;
        ensure!(count <= 10000, "semantic.index_capacity_exceeded");
        let expected:Option<String>=sqlx::query_scalar("SELECT generation FROM semantic_memory_generations WHERE partition_key=?1 AND state='ACTIVE'").bind(&partition.key).fetch_optional(&mut *tx).await?;
        let build = SemanticBuild {
            generation: uuid::Uuid::new_v4().to_string(),
            partition: partition.clone(),
            identity: identity.clone(),
            source_watermark,
            desired_nonce,
        };
        sqlx::query("INSERT INTO semantic_memory_generations(generation,partition_key,identity_json,identity_fingerprint,source_watermark,desired_nonce,expected_active,state,source_count,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,'STAGING',?8,?9)")
            .bind(&build.generation).bind(&partition.key).bind(serde_json::to_string(identity)?).bind(identity.fingerprint()).bind(source_watermark as i64).bind(nonce).bind(expected).bind(count).bind(now()).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO semantic_memory_sources(generation,memory_id,source_revision,body_bytes,payload_bytes) SELECT ?1,m.memory_id,r.revision,length(CAST(m.content AS BLOB)),length(CAST(m.content AS BLOB))+length(CAST(m.title AS BLOB)) FROM memories m JOIN semantic_memory_row_revisions r ON r.memory_id=m.memory_id WHERE r.partition_key=?2")
            .bind(&build.generation).bind(&partition.key).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(build)
    }
    async fn source_page(
        &self,
        build: &SemanticBuild,
        cursor: Option<&str>,
        limit: u16,
    ) -> Result<SemanticSourcePage> {
        let limit = page_limit(limit)?;
        let after = if let Some(cursor) = cursor {
            let (generation, id) = cursor
                .split_once('/')
                .ok_or_else(|| anyhow::anyhow!("semantic.cursor_invalid"))?;
            ensure!(generation == build.generation, "semantic.cursor_invalid");
            uuid::Uuid::parse_str(id)?;
            id
        } else {
            ""
        };
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        check_build(&mut tx, build, true).await?;
        if watermark(&mut tx, &build.partition.key).await? != build.source_watermark {
            return Ok(SemanticSourcePage {
                rows: vec![],
                next_cursor: None,
                complete: false,
            });
        }
        let metadata=sqlx::query("SELECT memory_id,source_revision,source_digest,payload_bytes FROM semantic_memory_sources WHERE generation=?1 AND memory_id>?2 ORDER BY memory_id LIMIT ?3")
            .bind(&build.generation).bind(after).bind(limit+1).fetch_all(&mut *tx).await?;
        let mut rows = Vec::new();
        let mut bytes = 0;
        let mut last = None;
        for meta in metadata.iter().take(limit as usize) {
            let size = meta.get::<i64, _>("payload_bytes");
            ensure!(
                (0..=65536).contains(&size),
                "semantic.source_budget_exceeded"
            );
            if bytes + size > 512 * 1024 {
                break;
            }
            bytes += size;
            let id = meta.get::<String, _>("memory_id");
            let row=sqlx::query("SELECT m.*,r.revision AS current_revision,r.partition_key AS current_partition FROM memories m JOIN semantic_memory_row_revisions r ON r.memory_id=m.memory_id WHERE m.memory_id=?1 AND r.partition_key=?2").bind(&id).bind(&build.partition.key).fetch_optional(&mut *tx).await?;
            let Some(row) = row else {
                return Ok(SemanticSourcePage {
                    rows: vec![],
                    next_cursor: None,
                    complete: false,
                });
            };
            if row.get::<i64, _>("current_revision") != meta.get::<i64, _>("source_revision")
                || row.get::<String, _>("current_partition") != build.partition.key
            {
                return Ok(SemanticSourcePage {
                    rows: vec![],
                    next_cursor: None,
                    complete: false,
                });
            }
            let memory = map_memory_row(row)?;
            let digest = memory_vector_source_digest(&memory);
            if let Some(expected) = meta.get::<Option<String>, _>("source_digest") {
                ensure!(expected == digest, "semantic.source_changed");
            }
            sqlx::query("UPDATE semantic_memory_sources SET source_digest=?3 WHERE generation=?1 AND memory_id=?2").bind(&build.generation).bind(&id).bind(&digest).execute(&mut *tx).await?;
            rows.push(SemanticSource {
                memory,
                source_revision: meta.get::<i64, _>("source_revision") as u64,
                source_digest: digest,
            });
            last = Some(format!("{}/{}", build.generation, id));
        }
        let next_cursor = if rows.len() < metadata.len() {
            last
        } else {
            None
        };
        tx.commit().await?;
        Ok(SemanticSourcePage {
            rows,
            next_cursor,
            complete: true,
        })
    }
    async fn stage_vectors(&self, build: &SemanticBuild, rows: &[SemanticVectorRow]) -> Result<()> {
        stage::stage_vectors(&self.pool, build, rows).await
    }
    async fn stage_privacy_exclusions(
        &self,
        build: &SemanticBuild,
        rows: &[SemanticPrivacyExclusion],
    ) -> Result<()> {
        stage::stage_privacy_exclusions(&self.pool, build, rows).await
    }
    async fn publish(&self, build: &SemanticBuild) -> Result<SemanticPublish> {
        stage::publish(&self.pool, build).await
    }
    async fn active(&self, partition: &SemanticPartition) -> Result<Option<SemanticActive>> {
        read::active(&self.pool, partition).await
    }
    async fn lease_active(&self, active: &SemanticActive) -> Result<SemanticActive> {
        read::lease_active(&self.pool, active).await
    }
    async fn release_lease(&self, lease: &str) -> Result<()> {
        sqlx::query("DELETE FROM semantic_memory_read_leases WHERE lease_id=?1")
            .bind(lease)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
    async fn vector_page(
        &self,
        active: &SemanticActive,
        cursor: Option<&str>,
        limit: u16,
    ) -> Result<SemanticVectorPage> {
        read::vector_page(&self.pool, active, cursor, limit).await
    }
    async fn invalidate(&self, partition: &SemanticPartition) -> Result<()> {
        partition.validate()?;
        sqlx::query("INSERT INTO semantic_memory_revisions(partition_key,revision) VALUES(?1,1) ON CONFLICT(partition_key) DO UPDATE SET revision=revision+1").bind(&partition.key).execute(&self.pool).await?;
        Ok(())
    }
    async fn discard_build(&self, build: &SemanticBuild) -> Result<()> {
        sqlx::query("UPDATE semantic_memory_generations SET state='OBSOLETE' WHERE generation=?1 AND state='STAGING'").bind(&build.generation).execute(&self.pool).await?;
        Ok(())
    }
    async fn cleanup_inactive(&self) -> Result<u32> {
        cleanup(&self.pool).await
    }
    async fn retire_partition(&self, partition: &SemanticPartition) -> Result<u32> {
        partition.validate()?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let count:i64=sqlx::query_scalar("SELECT COUNT(DISTINCT v.memory_id) FROM semantic_memory_vectors v JOIN semantic_memory_generations g ON v.generation=g.generation WHERE g.partition_key=?1 AND g.state='ACTIVE'").bind(&partition.key).fetch_one(&mut *tx).await?;
        sqlx::query(
            "UPDATE semantic_memory_generations SET state='OBSOLETE' WHERE partition_key=?1",
        )
        .bind(&partition.key)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(count.try_into()?)
    }
    async fn recover_staging(&self) -> Result<u32> {
        Ok(sqlx::query("UPDATE semantic_memory_generations SET state='OBSOLETE' WHERE generation IN(SELECT generation FROM semantic_memory_generations WHERE state='STAGING' LIMIT 500)")
            .execute(&self.pool).await?.rows_affected().try_into()?)
    }
}

async fn cleanup(pool: &SqlitePool) -> Result<u32> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut remaining = 500_i64;
    let n=sqlx::query("DELETE FROM semantic_memory_read_leases WHERE rowid IN(SELECT rowid FROM semantic_memory_read_leases WHERE expires_at<=?1 LIMIT ?2)").bind(now()).bind(remaining).execute(&mut *tx).await?.rows_affected();
    remaining -= n as i64;
    for table in ["semantic_memory_vectors", "semantic_memory_sources"] {
        let statement=format!("DELETE FROM {table} WHERE rowid IN(SELECT t.rowid FROM {table} t JOIN semantic_memory_generations g ON t.generation=g.generation WHERE g.state='OBSOLETE' AND NOT EXISTS(SELECT 1 FROM semantic_memory_read_leases l WHERE l.generation=g.generation AND l.expires_at>?1) LIMIT ?2)");
        let n = sqlx::query(&statement)
            .bind(now())
            .bind(remaining)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        remaining -= n as i64;
    }
    let n=sqlx::query("DELETE FROM semantic_memory_generations WHERE generation IN(SELECT g.generation FROM semantic_memory_generations g WHERE state='OBSOLETE' AND NOT EXISTS(SELECT 1 FROM semantic_memory_vectors v WHERE v.generation=g.generation) AND NOT EXISTS(SELECT 1 FROM semantic_memory_sources s WHERE s.generation=g.generation) AND NOT EXISTS(SELECT 1 FROM semantic_memory_read_leases l WHERE l.generation=g.generation) LIMIT ?1)").bind(remaining).execute(&mut *tx).await?.rows_affected();
    remaining -= n as i64;
    tx.commit().await?;
    Ok((500 - remaining) as u32)
}
