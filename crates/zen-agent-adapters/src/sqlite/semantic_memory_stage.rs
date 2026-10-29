use super::semantic_memory_store::{check_build, now, watermark};
use anyhow::{anyhow, ensure, Result};
use sqlx::{Row, SqliteConnection, SqlitePool};
use zen_agent_domain::*;

async fn source(
    conn: &mut SqliteConnection,
    build: &SemanticBuild,
    id: &MemoryId,
    revision: u64,
    digest: &str,
) -> Result<sqlx::sqlite::SqliteRow> {
    let row=sqlx::query("SELECT s.*,r.revision AS current_revision,r.partition_key AS current_partition,m.content AS current_body FROM semantic_memory_sources s LEFT JOIN semantic_memory_row_revisions r ON r.memory_id=s.memory_id LEFT JOIN memories m ON m.memory_id=s.memory_id WHERE s.generation=?1 AND s.memory_id=?2")
        .bind(&build.generation).bind(id.0.to_string()).fetch_optional(conn).await?.ok_or_else(||anyhow!("semantic.source_missing"))?;
    ensure!(
        row.get::<Option<i64>, _>("current_revision") == Some(revision.try_into()?)
            && row.get::<Option<String>, _>("current_partition").as_deref()
                == Some(build.partition.key.as_str()),
        "semantic.source_changed"
    );
    ensure!(
        row.get::<i64, _>("source_revision") as u64 == revision
            && row.get::<Option<String>, _>("source_digest").as_deref() == Some(digest),
        "semantic.source_digest_mismatch"
    );
    Ok(row)
}
pub(super) async fn stage_vectors(
    pool: &SqlitePool,
    build: &SemanticBuild,
    rows: &[SemanticVectorRow],
) -> Result<()> {
    ensure!(
        !rows.is_empty() && rows.len() <= 128,
        "semantic.stage_budget_exceeded"
    );
    for row in rows {
        validate_vector(&row.vector, build.identity.dimensions)?;
        ensure!(
            row.chunk_no < 16 && row.start_byte < row.end_byte,
            "semantic.chunk_invalid"
        );
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    check_build(&mut tx, build, true).await?;
    ensure!(
        watermark(&mut tx, &build.partition.key).await? == build.source_watermark,
        "semantic.source_changed"
    );
    for row in rows {
        let meta = source(
            &mut tx,
            build,
            &row.memory_id,
            row.source_revision,
            &row.source_digest,
        )
        .await?;
        ensure!(
            meta.get::<i64, _>("privacy_excluded") == 0,
            "semantic.source_privacy_excluded"
        );
        let body: &str = meta.get("current_body");
        let (start, end) = (row.start_byte as usize, row.end_byte as usize);
        ensure!(
            end <= body.len() && body.is_char_boundary(start) && body.is_char_boundary(end),
            "semantic.chunk_invalid"
        );
        let bytes = row
            .vector
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>();
        sqlx::query("INSERT INTO semantic_memory_vectors(generation,memory_id,chunk_no,source_revision,source_digest,start_byte,end_byte,dimensions,vector_f32le) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)")
            .bind(&build.generation).bind(row.memory_id.0.to_string()).bind(i64::from(row.chunk_no)).bind(i64::try_from(row.source_revision)?).bind(&row.source_digest).bind(i64::from(row.start_byte)).bind(i64::from(row.end_byte)).bind(i64::from(build.identity.dimensions)).bind(bytes).execute(&mut *tx).await?;
    }
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_vectors WHERE generation=?1")
            .bind(&build.generation)
            .fetch_one(&mut *tx)
            .await?;
    ensure!(
        count <= 10000 && count * 1536 <= 32 * 1024 * 1024,
        "semantic.index_capacity_exceeded"
    );
    tx.commit().await?;
    Ok(())
}
pub(super) async fn stage_privacy_exclusions(
    pool: &SqlitePool,
    build: &SemanticBuild,
    rows: &[SemanticPrivacyExclusion],
) -> Result<()> {
    ensure!(
        !rows.is_empty() && rows.len() <= 128,
        "semantic.stage_budget_exceeded"
    );
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    check_build(&mut tx, build, true).await?;
    ensure!(
        watermark(&mut tx, &build.partition.key).await? == build.source_watermark,
        "semantic.source_changed"
    );
    for row in rows {
        source(
            &mut tx,
            build,
            &row.memory_id,
            row.source_revision,
            &row.source_digest,
        )
        .await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM semantic_memory_vectors WHERE generation=?1 AND memory_id=?2",
        )
        .bind(&build.generation)
        .bind(row.memory_id.0.to_string())
        .fetch_one(&mut *tx)
        .await?;
        ensure!(count == 0, "semantic.source_already_vectorized");
        sqlx::query("UPDATE semantic_memory_sources SET privacy_excluded=1 WHERE generation=?1 AND memory_id=?2").bind(&build.generation).bind(row.memory_id.0.to_string()).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
pub(super) async fn publish(pool: &SqlitePool, build: &SemanticBuild) -> Result<SemanticPublish> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let generation = check_build(&mut tx, build, true).await?;
    if watermark(&mut tx, &build.partition.key).await? != build.source_watermark {
        return Ok(SemanticPublish::SourceChanged);
    }
    let source_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_sources WHERE generation=?1")
            .bind(&build.generation)
            .fetch_one(&mut *tx)
            .await?;
    ensure!(
        source_count == generation.get::<i64, _>("source_count"),
        "semantic.index_incomplete"
    );
    let changed:i64=sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_sources s LEFT JOIN semantic_memory_row_revisions r ON r.memory_id=s.memory_id WHERE s.generation=?1 AND (r.memory_id IS NULL OR r.revision!=s.source_revision OR r.partition_key!=?2)").bind(&build.generation).bind(&build.partition.key).fetch_one(&mut *tx).await?;
    if changed != 0 {
        return Ok(SemanticPublish::SourceChanged);
    }
    let incomplete:i64=sqlx::query_scalar(r#"SELECT COUNT(*) FROM semantic_memory_sources s WHERE s.generation=?1 AND (
      s.source_digest IS NULL OR
      (s.privacy_excluded=1 AND EXISTS(SELECT 1 FROM semantic_memory_vectors v WHERE v.generation=s.generation AND v.memory_id=s.memory_id)) OR
      (s.privacy_excluded=0 AND (
        (SELECT COUNT(*) FROM semantic_memory_vectors v WHERE v.generation=s.generation AND v.memory_id=s.memory_id) NOT BETWEEN 1 AND 16 OR
        (SELECT MIN(chunk_no) FROM semantic_memory_vectors v WHERE v.generation=s.generation AND v.memory_id=s.memory_id)!=0 OR
        (SELECT MAX(chunk_no)+1 FROM semantic_memory_vectors v WHERE v.generation=s.generation AND v.memory_id=s.memory_id)!=(SELECT COUNT(*) FROM semantic_memory_vectors v WHERE v.generation=s.generation AND v.memory_id=s.memory_id) OR
        (SELECT MIN(start_byte) FROM semantic_memory_vectors v WHERE v.generation=s.generation AND v.memory_id=s.memory_id)!=0 OR
        (SELECT MAX(end_byte) FROM semantic_memory_vectors v WHERE v.generation=s.generation AND v.memory_id=s.memory_id)!=s.body_bytes)))"#)
        .bind(&build.generation).fetch_one(&mut *tx).await?;
    ensure!(incomplete == 0, "semantic.index_incomplete");
    let gaps:i64=sqlx::query_scalar("SELECT COUNT(*) FROM (SELECT start_byte,LAG(end_byte) OVER(PARTITION BY memory_id ORDER BY chunk_no) AS previous_end FROM semantic_memory_vectors WHERE generation=?1) WHERE previous_end IS NOT NULL AND start_byte>previous_end").bind(&build.generation).fetch_one(&mut *tx).await?;
    ensure!(gaps == 0, "semantic.index_incomplete");
    let invalid:i64=sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_vectors v JOIN semantic_memory_sources s ON s.generation=v.generation AND s.memory_id=v.memory_id WHERE v.generation=?1 AND (v.dimensions!=384 OR length(v.vector_f32le)!=1536 OR v.source_revision!=s.source_revision OR v.source_digest!=s.source_digest OR v.end_byte>s.body_bytes)").bind(&build.generation).fetch_one(&mut *tx).await?;
    ensure!(invalid == 0, "semantic.vector_corrupt");
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_vectors WHERE generation=?1")
            .bind(&build.generation)
            .fetch_one(&mut *tx)
            .await?;
    ensure!(
        count <= 10000 && count * 1536 <= 32 * 1024 * 1024,
        "semantic.index_capacity_exceeded"
    );
    let current:Option<String>=sqlx::query_scalar("SELECT generation FROM semantic_memory_generations WHERE partition_key=?1 AND state='ACTIVE'").bind(&build.partition.key).fetch_optional(&mut *tx).await?;
    if current != generation.get::<Option<String>, _>("expected_active") {
        return Ok(SemanticPublish::GenerationConflict);
    }
    let leased:i64=sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_read_leases l JOIN semantic_memory_generations g ON g.generation=l.generation WHERE g.partition_key=?1 AND g.state='PREVIOUS' AND l.expires_at>?2").bind(&build.partition.key).bind(now()).fetch_one(&mut *tx).await?;
    if leased > 0 {
        return Ok(SemanticPublish::GenerationConflict);
    }
    sqlx::query("UPDATE semantic_memory_generations SET state='OBSOLETE' WHERE partition_key=?1 AND state='PREVIOUS'").bind(&build.partition.key).execute(&mut *tx).await?;
    sqlx::query("UPDATE semantic_memory_generations SET state='PREVIOUS' WHERE partition_key=?1 AND state='ACTIVE'").bind(&build.partition.key).execute(&mut *tx).await?;
    sqlx::query("UPDATE semantic_memory_generations SET state='ACTIVE',expected_vector_count=?2 WHERE generation=?1 AND state='STAGING'").bind(&build.generation).bind(count).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(SemanticPublish::Activated)
}
