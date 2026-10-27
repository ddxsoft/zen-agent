use super::sqlite::*;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::mobile_access::*;
fn status(s: PublicTurnStatus) -> &'static str {
    match s {
        PublicTurnStatus::Queued => "queued",
        PublicTurnStatus::Running => "running",
        PublicTurnStatus::AwaitingApproval => "awaiting_approval",
        PublicTurnStatus::Cancelling => "cancelling",
        PublicTurnStatus::Succeeded => "succeeded",
        PublicTurnStatus::Failed => "failed",
        PublicTurnStatus::Cancelled => "cancelled",
        PublicTurnStatus::Interrupted => "interrupted",
    }
}
async fn write(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    r: &MessageAdmission,
    expected: u64,
) -> AccessResult<()> {
    let count=sqlx::query("UPDATE message_admissions SET status=?,revision=?,owner_epoch=?,execution_blocked=?,body=? WHERE owner=? AND turn_id=? AND revision=?")
        .bind(status(r.status)).bind(r.revision as i64).bind(r.owner_epoch.to_string()).bind(r.execution_blocked).bind(encode(r)?).bind(owner_key(&r.owner)).bind(&r.turn_id).bind(expected as i64).execute(&mut **tx).await.map_err(db_error)?.rows_affected();
    if count != 1 {
        return Err(AccessError::conflict());
    }
    Ok(())
}
pub(super) async fn bind(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
    title: Option<&str>,
) -> AccessResult<OwnedSession> {
    text_id(id)?;
    title_valid(title)?;
    let mut tx = s.transaction().await?;
    if let Some(row) = sqlx::query("SELECT owner,body FROM session_owners WHERE session_id=?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
    {
        if row.get::<String, _>("owner") != owner_key(o) {
            return Err(AccessError::not_found());
        }
        let old: OwnedSession = decode(row.get("body"))?;
        if old.title.as_deref() != title {
            return Err(AccessError::conflict());
        }
        return Ok(old);
    }
    let result = OwnedSession {
        session_id: id.into(),
        owner: o.clone(),
        title: title.map(str::to_owned),
        created_at: s.now(),
    };
    sqlx::query("INSERT INTO session_owners(owner,session_id,body) VALUES(?,?,?)")
        .bind(owner_key(o))
        .bind(id)
        .bind(encode(&result)?)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(result)
}
pub(super) async fn session(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
) -> AccessResult<Option<OwnedSession>> {
    sqlx::query("SELECT body FROM session_owners WHERE owner=? AND session_id=?")
        .bind(owner_key(o))
        .bind(id)
        .fetch_optional(&s.pool)
        .await
        .map_err(db_error)?
        .map(|r| decode(r.get("body")))
        .transpose()
}
pub(super) async fn sessions(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    q: &PageQuery,
) -> AccessResult<Page<OwnedSession>> {
    if q.kind.is_some() {
        return Err(AccessError::invalid_input());
    }
    let after = s.after(o, "sessions", q)?;
    let rows = sqlx::query(
        "SELECT seq,body FROM session_owners WHERE owner=? AND seq<? ORDER BY seq DESC LIMIT ?",
    )
    .bind(owner_key(o))
    .bind(after)
    .bind((q.limit + 1) as i64)
    .fetch_all(&s.pool)
    .await
    .map_err(db_error)?;
    s.page(o, "sessions", q, rows)
}
pub(super) async fn claim(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
    c: &MessageCommand,
    d: &str,
    turn: &str,
) -> AccessResult<AdmissionClaim> {
    let mut tx = s.transaction().await?;
    let result = claim_in(s, &mut tx, o, id, c, d, turn).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(result)
}
pub(super) async fn claim_in(
    s: &SqliteAccessStore,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    o: &OwnerKey,
    id: &str,
    c: &MessageCommand,
    d: &str,
    turn: &str,
) -> AccessResult<AdmissionClaim> {
    text_id(&c.client_message_id)?;
    text_id(turn)?;
    text_id(d)?;
    if c.client_message_id.chars().count() > 128
        || c.text.is_empty()
        || c.text.len() > 16384
        || c.context_refs.len() > 8
    {
        return Err(AccessError::invalid_input());
    }
    let own: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM session_owners WHERE owner=? AND session_id=?)",
    )
    .bind(owner_key(o))
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)?;
    if !own {
        return Err(AccessError::not_found());
    }
    if let Some(row)=sqlx::query("SELECT body FROM message_admissions WHERE owner=? AND session_id=? AND client_message_id=?").bind(owner_key(o)).bind(id).bind(&c.client_message_id).fetch_optional(&mut **tx).await.map_err(db_error)? {
        let old:MessageAdmission=decode(row.get("body"))?;if old.input_digest!=d{return Err(AccessError::conflict())}return Ok(AdmissionClaim::Replay(old));
    }
    let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM message_admissions WHERE owner=? AND session_id=? AND execution_blocked=1)").bind(owner_key(o)).bind(id).fetch_one(&mut **tx).await.map_err(db_error)?;
    if blocked {
        return Err(AccessError::conflict());
    }
    let active: i64 =
        sqlx::query_scalar("SELECT count(*) FROM message_admissions WHERE execution_blocked=1")
            .fetch_one(&mut **tx)
            .await
            .map_err(db_error)?;
    if active >= 2 {
        return Err(AccessError::new("turn_capacity", 429, true));
    }
    let now = s.now();
    let result = MessageAdmission {
        owner: o.clone(),
        session_id: id.into(),
        client_message_id: c.client_message_id.clone(),
        turn_id: turn.into(),
        input_digest: d.into(),
        status: PublicTurnStatus::Queued,
        revision: 0,
        owner_epoch: s.epoch(),
        execution_blocked: true,
        final_message_id: None,
        reason_code: None,
        created_at: now,
        updated_at: now,
    };
    sqlx::query("INSERT INTO message_admissions(owner,session_id,client_message_id,turn_id,input_digest,status,revision,owner_epoch,execution_blocked,body,command_json) VALUES(?,?,?,?,?,'queued',0,?,1,?,?)").bind(owner_key(o)).bind(id).bind(&c.client_message_id).bind(turn).bind(d).bind(s.epoch().to_string()).bind(encode(&result)?).bind(encode(c)?).execute(&mut **tx).await.map_err(db_error)?;
    Ok(AdmissionClaim::Created(result))
}
pub(super) async fn get(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
    turn: &str,
) -> AccessResult<Option<MessageAdmission>> {
    sqlx::query("SELECT body FROM message_admissions WHERE owner=? AND session_id=? AND turn_id=?")
        .bind(owner_key(o))
        .bind(id)
        .bind(turn)
        .fetch_optional(&s.pool)
        .await
        .map_err(db_error)?
        .map(|r| decode(r.get("body")))
        .transpose()
}
pub(super) async fn list(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
    q: &PageQuery,
) -> AccessResult<Page<MessageAdmission>> {
    if session(s, o, id).await?.is_none() {
        return Err(AccessError::not_found());
    }
    if q.kind.is_some() {
        return Err(AccessError::invalid_input());
    }
    let scope = format!("messages:{id}");
    let after = s.after(o, &scope, q)?;
    let rows=sqlx::query("SELECT seq,body FROM message_admissions WHERE owner=? AND session_id=? AND seq<? ORDER BY seq DESC LIMIT ?").bind(owner_key(o)).bind(id).bind(after).bind((q.limit+1) as i64).fetch_all(&s.pool).await.map_err(db_error)?;
    s.page(o, &scope, q, rows)
}
pub(super) async fn cas(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    turn: &str,
    revision: u64,
    u: &TurnUpdate,
) -> AccessResult<MessageAdmission> {
    let mut tx = s.transaction().await?;
    let row = sqlx::query("SELECT body FROM message_admissions WHERE owner=? AND turn_id=?")
        .bind(owner_key(o))
        .bind(turn)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or_else(AccessError::not_found)?;
    let mut r: MessageAdmission = decode(row.get("body"))?;
    if r.revision != revision
        || r.owner_epoch != u.owner_epoch
        || u.owner_epoch != s.epoch()
        || !r.status.can_transition_to(u.status)
    {
        return Err(AccessError::conflict());
    }
    if !r.status.is_active() {
        if r.status == u.status
            && r.execution_blocked == u.execution_blocked
            && r.final_message_id == u.final_message_id
            && r.reason_code == u.reason_code
        {
            return Ok(r);
        }
        return Err(AccessError::conflict());
    }
    if (u.status.is_active() && !u.execution_blocked)
        || (u.status == PublicTurnStatus::Interrupted && !u.execution_blocked)
        || (matches!(
            u.status,
            PublicTurnStatus::Succeeded | PublicTurnStatus::Cancelled | PublicTurnStatus::Failed
        ) && u.execution_blocked)
        || (u.status == PublicTurnStatus::Succeeded
            && u.final_message_id.as_ref().is_none_or(|id| id.is_empty()))
    {
        return Err(AccessError::invalid_input());
    }
    if u.reason_code.as_ref().is_some_and(|r| r.len() > 128)
        || u.final_message_id.as_ref().is_some_and(|r| r.len() > 512)
    {
        return Err(AccessError::invalid_input());
    }
    r.status = u.status;
    r.execution_blocked = u.execution_blocked;
    r.final_message_id = u.final_message_id.clone();
    r.reason_code = u.reason_code.clone();
    r.revision += 1;
    r.updated_at = s.now();
    write(&mut tx, &r, revision).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(r)
}
pub(super) async fn recover(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    epoch: Uuid,
    now: OffsetDateTime,
) -> AccessResult<usize> {
    if epoch == s.epoch() {
        return Err(AccessError::conflict());
    }
    let mut tx = s.transaction().await?;
    let rows=sqlx::query("SELECT body FROM message_admissions WHERE owner=? AND owner_epoch=? AND execution_blocked=1").bind(owner_key(o)).bind(epoch.to_string()).fetch_all(&mut *tx).await.map_err(db_error)?;
    let mut count = 0;
    for row in rows {
        let mut r: MessageAdmission = decode(row.get("body"))?;
        if !r.status.is_active() && r.status != PublicTurnStatus::Interrupted {
            continue;
        }
        let old = r.revision;
        r.status = PublicTurnStatus::Interrupted;
        r.execution_blocked = true;
        r.reason_code = Some("process_restarted".into());
        r.owner_epoch = s.epoch();
        r.revision += 1;
        r.updated_at = now;
        write(&mut tx, &r, old).await?;
        count += 1;
    }
    tx.commit().await.map_err(db_error)?;
    Ok(count)
}
/// Service shutdown fence: one transaction preserves terminal records and all retained blocks.
pub(super) async fn interrupt_current(s: &SqliteAccessStore, o: &OwnerKey) -> AccessResult<usize> {
    let mut tx = s.transaction().await?;
    let rows=sqlx::query("SELECT body FROM message_admissions WHERE owner=? AND owner_epoch=? AND execution_blocked=1")
        .bind(owner_key(o)).bind(s.epoch().to_string()).fetch_all(&mut *tx).await.map_err(db_error)?;
    let mut count = 0;
    for row in rows {
        let mut r: MessageAdmission = decode(row.get("body"))?;
        if !r.status.is_active() {
            continue;
        }
        let old = r.revision;
        r.revision += 1;
        r.status = PublicTurnStatus::Interrupted;
        r.execution_blocked = true;
        r.final_message_id = None;
        r.reason_code = Some("shutdown_unconfirmed".into());
        r.updated_at = s.now();
        write(&mut tx, &r, old).await?;
        count += 1;
    }
    tx.commit().await.map_err(db_error)?;
    Ok(count)
}
pub(super) async fn confirm(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    turn: &str,
    reason: &str,
) -> AccessResult<MessageAdmission> {
    if reason.trim().is_empty() || reason.len() > 2048 {
        return Err(AccessError::invalid_input());
    }
    let mut tx = s.transaction().await?;
    let row = sqlx::query("SELECT body FROM message_admissions WHERE owner=? AND turn_id=?")
        .bind(owner_key(o))
        .bind(turn)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or_else(AccessError::not_found)?;
    let mut r: MessageAdmission = decode(row.get("body"))?;
    if r.status != PublicTurnStatus::Interrupted || !r.execution_blocked {
        return Err(AccessError::conflict());
    }
    let old = r.revision;
    r.execution_blocked = false;
    r.owner_epoch = s.epoch();
    r.revision += 1;
    r.reason_code = Some("operator_confirmed_stopped".into());
    r.updated_at = s.now();
    write(&mut tx, &r, old).await?;
    sqlx::query(
        "UPDATE message_admissions SET stop_confirmation_reason=? WHERE owner=? AND turn_id=?",
    )
    .bind(reason)
    .bind(owner_key(o))
    .bind(turn)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(r)
}

pub(super) async fn history(
    s: &SqliteAccessStore,
    o: &OwnerKey,
    id: &str,
    q: &PageQuery,
) -> AccessResult<Page<StoredMessageRecord>> {
    if session(s, o, id).await?.is_none() {
        return Err(AccessError::not_found());
    }
    if q.kind.is_some() {
        return Err(AccessError::invalid_input());
    }
    let scope = format!("history:{id}");
    let after = s.after(o, &scope, q)?;
    let rows=sqlx::query("SELECT seq,body FROM (SELECT seq*2 AS seq,json_object('admission',json(body),'command',json(command_json),'assistant',json('false')) AS body FROM message_admissions WHERE owner=? AND session_id=? UNION ALL SELECT seq*2+1 AS seq,json_object('admission',json(body),'command',json(command_json),'assistant',json('true')) AS body FROM message_admissions WHERE owner=? AND session_id=? AND status='succeeded' AND json_extract(body,'$.final_message_id') IS NOT NULL) WHERE seq<? ORDER BY seq DESC LIMIT ?")
        .bind(owner_key(o)).bind(id).bind(owner_key(o)).bind(id).bind(after).bind((q.limit+1)as i64).fetch_all(&s.pool).await.map_err(db_error)?;
    s.page(o, &scope, q, rows)
}
