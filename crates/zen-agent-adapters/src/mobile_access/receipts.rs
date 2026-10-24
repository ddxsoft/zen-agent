use super::sqlite::*;
use sqlx::Row;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::mobile_access::*;
fn expired() -> AccessError {
    AccessError::new("result_expired", 410, false)
}
fn visible(row: sqlx::sqlite::SqliteRow, now: OffsetDateTime) -> AccessResult<Option<Receipt>> {
    if row.get::<i64, _>("retire_at") <= stamp(now)? {
        return Ok(None);
    }
    if row.get::<i64, _>("expires_at") <= stamp(now)? {
        return Err(expired());
    }
    let body = row.get::<Option<String>, _>("body").ok_or_else(expired)?;
    let mut receipt: Receipt = decode(&body)?;
    receipt.kind = row.get("kind");
    Ok(Some(receipt))
}
pub(super) async fn commit(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    b: &ToolBinding,
    r: &str,
    d: &str,
    v: &VerifiedToolResult,
) -> AccessResult<Receipt> {
    text_id(r)?;
    text_id(d)?;
    if v.binding_revision != b.revision
        || v.schema_digest != b.output_schema.sha256
        || v.mcp_bytes > b.max_mcp_result_bytes
        || v.executor_bytes > b.max_executor_bytes
    {
        return Err(AccessError::invalid_result());
    }
    let now = s.now();
    let mut tx = s.transaction().await?;
    sqlx::query(
        "DELETE FROM receipts WHERE owner=? AND binding_id=? AND request_id=? AND retire_at<=?",
    )
    .bind(owner_key(o))
    .bind(&b.id)
    .bind(r)
    .bind(stamp(now)?)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    if let Some(row) =
        sqlx::query("SELECT * FROM receipts WHERE owner=? AND binding_id=? AND request_id=?")
            .bind(owner_key(o))
            .bind(&b.id)
            .bind(r)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
    {
        if row.get::<String, _>("input_digest") != d
            || row.get::<String, _>("binding_revision") != b.revision
        {
            return Err(AccessError::conflict());
        }
        return visible(row, now)?.ok_or_else(expired);
    }
    let receipt = Receipt {
        id: Uuid::new_v4().to_string(),
        owner: o.clone(),
        binding_id: b.id.clone(),
        kind: b.content_kind.clone(),
        request_id: r.into(),
        input_digest: d.into(),
        result: v.clone(),
        created_at: now,
        expires_at: now + Duration::hours(24),
    };
    let body = encode(&receipt)?;
    if body.len() > 65536 {
        return Err(AccessError::new("result_too_large", 413, false));
    }
    sqlx::query("INSERT INTO receipts(owner,id,binding_id,binding_revision,request_id,input_digest,kind,body,expires_at,retire_at) VALUES(?,?,?,?,?,?,?,?,?,?)").bind(owner_key(o)).bind(&receipt.id).bind(&b.id).bind(&b.revision).bind(r).bind(d).bind(&b.content_kind).bind(body).bind(stamp(receipt.expires_at)?).bind(stamp(now+Duration::days(7))?).execute(&mut *tx).await.map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(receipt)
}
pub(super) async fn get(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
    n: OffsetDateTime,
) -> AccessResult<Option<Receipt>> {
    match sqlx::query("SELECT * FROM receipts WHERE owner=? AND id=?")
        .bind(owner_key(o))
        .bind(id)
        .fetch_optional(&s.pool)
        .await
        .map_err(db_error)?
    {
        Some(row) => visible(row, n),
        None => Ok(None),
    }
}
pub(super) async fn find(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    b: &str,
    r: &str,
    d: &str,
    n: OffsetDateTime,
) -> AccessResult<Option<Receipt>> {
    let Some(row) =
        sqlx::query("SELECT * FROM receipts WHERE owner=? AND binding_id=? AND request_id=?")
            .bind(owner_key(o))
            .bind(b)
            .bind(r)
            .fetch_optional(&s.pool)
            .await
            .map_err(db_error)?
    else {
        return Ok(None);
    };
    if row.get::<i64, _>("retire_at") <= stamp(n)? {
        return Ok(None);
    }
    if row.get::<String, _>("input_digest") != d {
        return Err(AccessError::conflict());
    }
    visible(row, n)
}
pub(super) async fn cleanup(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    n: OffsetDateTime,
    l: usize,
) -> AccessResult<usize> {
    if l == 0 || l > 100 {
        return Err(AccessError::invalid_input());
    }
    let mut tx = s.transaction().await?;
    let rows=sqlx::query("SELECT seq,retire_at FROM receipts WHERE owner=? AND (retire_at<=? OR (expires_at<=? AND body IS NOT NULL)) ORDER BY seq LIMIT ?").bind(owner_key(o)).bind(stamp(n)?).bind(stamp(n)?).bind(l as i64).fetch_all(&mut *tx).await.map_err(db_error)?;
    for row in &rows {
        let sql = if row.get::<i64, _>("retire_at") <= stamp(n)? {
            "DELETE FROM receipts WHERE owner=? AND seq=?"
        } else {
            "UPDATE receipts SET body=NULL WHERE owner=? AND seq=?"
        };
        sqlx::query(sql)
            .bind(owner_key(o))
            .bind(row.get::<i64, _>("seq"))
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;
    Ok(rows.len())
}
