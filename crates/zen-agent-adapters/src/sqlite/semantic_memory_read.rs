use super::semantic_memory_store::{check_build, now, page_limit, watermark};
use anyhow::{anyhow, ensure, Result};
use sqlx::{Row, SqlitePool};
use zen_agent_domain::*;

pub(super) async fn active(
    pool: &SqlitePool,
    partition: &SemanticPartition,
) -> Result<Option<SemanticActive>> {
    partition.validate()?;
    let mut tx = pool.begin().await?;
    let row=sqlx::query("SELECT g.*, (SELECT COUNT(*) FROM semantic_memory_vectors v WHERE v.generation=g.generation) AS vector_count,(SELECT COUNT(*) FROM semantic_memory_sources s WHERE s.generation=g.generation AND privacy_excluded=1) AS excluded FROM semantic_memory_generations g WHERE partition_key=?1 AND state='ACTIVE'").bind(&partition.key).fetch_optional(&mut *tx).await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let current = watermark(&mut tx, &partition.key).await?;
    let build = SemanticBuild {
        generation: row.get("generation"),
        partition: partition.clone(),
        identity: serde_json::from_str(row.get("identity_json"))?,
        source_watermark: row.get::<i64, _>("source_watermark") as u64,
        desired_nonce: row.get::<i64, _>("desired_nonce") as u64,
    };
    let sources: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_sources WHERE generation=?1")
            .bind(&build.generation)
            .fetch_one(&mut *tx)
            .await?;
    let complete = current == build.source_watermark
        && sources == row.get::<i64, _>("source_count")
        && row.get::<Option<i64>, _>("expected_vector_count") == Some(row.get("vector_count"))
        && row.get::<String, _>("identity_fingerprint") == build.identity.fingerprint();
    let active = SemanticActive {
        complete,
        source_watermark: current,
        vector_count: row.get::<i64, _>("vector_count").try_into()?,
        privacy_excluded_count: row.get::<i64, _>("excluded").try_into()?,
        build,
        lease_id: None,
    };
    tx.commit().await?;
    Ok(Some(active))
}
pub(super) async fn lease_active(
    pool: &SqlitePool,
    active: &SemanticActive,
) -> Result<SemanticActive> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = check_build(&mut tx, &active.build, false).await?;
    ensure!(
        row.get::<String, _>("state") == "ACTIVE"
            && watermark(&mut tx, &active.build.partition.key).await?
                == active.build.source_watermark,
        "semantic.index_stale"
    );
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_read_leases WHERE expires_at>?1")
            .bind(now())
            .fetch_one(&mut *tx)
            .await?;
    ensure!(count < 256, "semantic.read_lease_capacity_exceeded");
    let lease = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO semantic_memory_read_leases VALUES(?1,?2,?3)")
        .bind(&lease)
        .bind(&active.build.generation)
        .bind(now() + 5)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let mut leased = active.clone();
    leased.lease_id = Some(lease);
    Ok(leased)
}
pub(super) async fn vector_page(
    pool: &SqlitePool,
    active: &SemanticActive,
    cursor: Option<&str>,
    limit: u16,
) -> Result<SemanticVectorPage> {
    let limit = page_limit(limit)?;
    let mut tx = pool.begin().await?;
    let generation = check_build(&mut tx, &active.build, false).await?;
    ensure!(
        matches!(generation.get::<&str, _>("state"), "ACTIVE" | "PREVIOUS")
            && watermark(&mut tx, &active.build.partition.key).await?
                == active.build.source_watermark,
        "semantic.index_stale"
    );
    if let Some(lease) = &active.lease_id {
        let exists:i64=sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_read_leases WHERE lease_id=?1 AND generation=?2 AND expires_at>?3").bind(lease).bind(&active.build.generation).bind(now()).fetch_one(&mut *tx).await?;
        ensure!(exists == 1, "semantic.read_lease_expired");
    } else {
        ensure!(
            generation.get::<&str, _>("state") == "ACTIVE",
            "semantic.read_lease_required"
        );
    }
    let (after_id, after_chunk) = if let Some(cursor) = cursor {
        let (generation, rest) = cursor
            .split_once('/')
            .ok_or_else(|| anyhow!("semantic.cursor_invalid"))?;
        ensure!(
            generation == active.build.generation,
            "semantic.cursor_invalid"
        );
        let (id, chunk) = rest
            .split_once('/')
            .ok_or_else(|| anyhow!("semantic.cursor_invalid"))?;
        uuid::Uuid::parse_str(id)?;
        (id, chunk.parse::<i64>()?)
    } else {
        ("", -1)
    };
    let data=sqlx::query("SELECT v.*,r.revision AS current_revision,r.partition_key AS current_partition FROM semantic_memory_vectors v LEFT JOIN semantic_memory_row_revisions r ON r.memory_id=v.memory_id WHERE v.generation=?1 AND r.partition_key=?5 AND (v.memory_id>?2 OR (v.memory_id=?2 AND v.chunk_no>?3)) ORDER BY v.memory_id,v.chunk_no LIMIT ?4").bind(&active.build.generation).bind(after_id).bind(after_chunk).bind(limit+1).bind(&active.build.partition.key).fetch_all(&mut *tx).await?;
    let mut rows = Vec::new();
    let mut last = None;
    for row in data.iter().take(limit as usize) {
        ensure!(
            row.get::<Option<i64>, _>("current_revision") == Some(row.get("source_revision"))
                && row.get::<Option<String>, _>("current_partition").as_deref()
                    == Some(active.build.partition.key.as_str()),
            "semantic.source_changed"
        );
        let id = row.get::<String, _>("memory_id");
        let chunk = row.get::<i64, _>("chunk_no");
        let dimensions: u16 = row.get::<i64, _>("dimensions").try_into()?;
        ensure!(
            dimensions == active.build.identity.dimensions,
            "semantic.vector_corrupt"
        );
        let bytes: &[u8] = row.get("vector_f32le");
        ensure!(
            bytes.len() == usize::from(dimensions) * 4,
            "semantic.vector_corrupt"
        );
        let vector = bytes
            .chunks_exact(4)
            .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
            .collect::<Vec<_>>();
        validate_vector(&vector, dimensions)?;
        rows.push(SemanticVectorRow {
            memory_id: MemoryId(uuid::Uuid::parse_str(&id)?),
            chunk_no: chunk.try_into()?,
            source_revision: row.get::<i64, _>("source_revision").try_into()?,
            source_digest: row.get("source_digest"),
            start_byte: row.get::<i64, _>("start_byte").try_into()?,
            end_byte: row.get::<i64, _>("end_byte").try_into()?,
            vector,
        });
        last = Some(format!("{}/{id}/{chunk}", active.build.generation));
    }
    let next_cursor = if data.len() > rows.len() { last } else { None };
    tx.commit().await?;
    Ok(SemanticVectorPage { rows, next_cursor })
}
