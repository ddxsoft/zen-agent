use super::sqlite::*;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::mobile_access::*;
pub(super) async fn save(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
    title: Option<&str>,
    now: OffsetDateTime,
) -> AccessResult<ArtifactSaveOutcome> {
    title_valid(title)?;
    let mut tx = s.transaction().await?;
    if let Some(row) =
        sqlx::query("SELECT body FROM artifacts WHERE owner=? AND source_result_id=?")
            .bind(owner_key(o))
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
    {
        let artifact: Artifact = decode(row.get("body"))?;
        if artifact.title.as_deref() != title {
            return Err(AccessError::conflict());
        }
        return Ok(ArtifactSaveOutcome {
            artifact,
            created: false,
        });
    }
    let row = sqlx::query("SELECT * FROM receipts WHERE owner=? AND id=?")
        .bind(owner_key(o))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or_else(AccessError::not_found)?;
    if row.get::<i64, _>("retire_at") <= stamp(now)? {
        return Err(AccessError::not_found());
    }
    if row.get::<i64, _>("expires_at") <= stamp(now)? {
        return Err(AccessError::new("result_expired", 410, false));
    }
    let raw = row
        .get::<Option<String>, _>("body")
        .ok_or_else(|| AccessError::new("result_expired", 410, false))?;
    let receipt: Receipt = decode(&raw)?;
    let artifact = Artifact {
        id: Uuid::new_v4().to_string(),
        owner: o.clone(),
        source_result_id: id.into(),
        binding_id: receipt.binding_id,
        title: title.map(str::to_owned),
        content: receipt.result,
        input_digest: receipt.input_digest,
        created_at: now,
    };
    sqlx::query("INSERT INTO artifacts(owner,id,source_result_id,kind,body) VALUES(?,?,?,?,?)")
        .bind(owner_key(o))
        .bind(&artifact.id)
        .bind(id)
        .bind(row.get::<String, _>("kind"))
        .bind(encode(&artifact)?)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(ArtifactSaveOutcome {
        artifact,
        created: true,
    })
}
pub(super) async fn get(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
) -> AccessResult<Option<Artifact>> {
    sqlx::query("SELECT body FROM artifacts WHERE owner=? AND id=?")
        .bind(owner_key(o))
        .bind(id)
        .fetch_optional(&s.pool)
        .await
        .map_err(db_error)?
        .map(|r| decode(r.get("body")))
        .transpose()
}
pub(super) async fn list(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    q: &PageQuery,
) -> AccessResult<Page<Artifact>> {
    let after = s.after(o, "artifacts", q)?;
    let rows=sqlx::query("SELECT seq,body FROM artifacts WHERE owner=? AND seq<? AND (? IS NULL OR kind=?) ORDER BY seq DESC LIMIT ?").bind(owner_key(o)).bind(after).bind(q.kind.as_deref()).bind(q.kind.as_deref()).bind((q.limit+1) as i64).fetch_all(&s.pool).await.map_err(db_error)?;
    s.page(o, "artifacts", q, rows)
}
