//! Storage admission helpers. Call with the caller's BEGIN IMMEDIATE connection
//! so current configuration, retained bytes and the new reservation are atomic.
use anyhow::{ensure, Context, Result};
use sqlx::SqliteConnection;
use zen_agent_domain::{SessionId, TeamAuditEvent, UserId};

pub(super) async fn owner_storage_bytes(
    conn: &mut SqliteConnection,
    owner: &UserId,
) -> Result<u64> {
    // Metered directories replace copied inputs and installed clones. Pending
    // copies and real transfer/candidate jobs retain their separate reservation.
    let used: i64 = sqlx::query_scalar(
        "SELECT
        COALESCE((SELECT SUM(v.size) FROM workspace_file_versions v
          JOIN workspace_files f ON f.file_id=v.file_id WHERE f.owner_id=?1),0)
        + COALESCE((SELECT SUM(size) FROM workspace_artifacts WHERE owner_id=?1),0)
        + COALESCE((SELECT SUM(size) FROM workspace_file_reservations WHERE owner_id=?1),0)
        + COALESCE((SELECT SUM(i.size) FROM session_input_snapshots i
          JOIN session_containers c ON c.session_id=i.session_id
          WHERE c.owner_id=?1 AND c.state!='Cleaned' AND (i.copied=0 OR NOT EXISTS(
            SELECT 1 FROM session_storage_measurements m WHERE m.session_id=c.session_id AND m.bytes IS NOT NULL))),0)
        + COALESCE((SELECT SUM(m.bytes) FROM session_storage_measurements m
          JOIN session_containers c ON c.session_id=m.session_id WHERE m.owner_id=?1 AND c.state!='Cleaned'),0)
        + COALESCE((SELECT SUM(r.size) FROM session_repository_preparations r WHERE r.owner_id=?1
          AND (r.state NOT IN ('Ready','NeedsAttention') OR NOT EXISTS(
            SELECT 1 FROM session_storage_measurements m WHERE m.session_id=r.session_id AND m.bytes IS NOT NULL))),0)
        + COALESCE((SELECT SUM(bytes) FROM repository_publish_candidates WHERE owner_id=?1),0)",
    )
    .bind(owner.0.to_string())
    .fetch_one(conn)
    .await?;
    u64::try_from(used).context("workspace.invalid_storage_usage")
}

pub(super) async fn ensure_owner_storage_capacity(
    conn: &mut SqliteConnection,
    owner: &UserId,
    additional: u64,
    platform_limit: u64,
) -> Result<()> {
    let quota: i64 = sqlx::query_scalar(
        "SELECT max_storage_bytes FROM team_users WHERE user_id=? AND enabled=1",
    )
    .bind(owner.0.to_string())
    .fetch_optional(&mut *conn)
    .await?
    .context("workspace.not_found")?;
    let limit = u64::try_from(quota)
        .context("workspace.invalid_storage_quota")?
        .min(platform_limit);
    ensure!(
        !unknown_storage(conn, owner).await?,
        "workspace.storage_needs_review"
    );
    let used = owner_storage_bytes(conn, owner).await?;
    ensure!(
        additional <= i64::MAX as u64 && used.checked_add(additional).is_some_and(|n| n <= limit),
        "workspace.quota_exceeded"
    );
    Ok(())
}

pub(super) async fn unknown_storage(conn: &mut SqliteConnection, owner: &UserId) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM session_storage_measurements m JOIN session_containers c ON c.session_id=m.session_id WHERE m.owner_id=? AND m.needs_review=1 AND c.state!='Cleaned')")
        .bind(owner.0.to_string()).fetch_one(conn).await?)
}

pub(super) async fn record_session_storage(
    store: &super::SqliteRuntimeStateStore,
    owner: &UserId,
    session: &SessionId,
    bytes: Option<u64>,
    platform_limit: u64,
) -> Result<bool> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let uid = owner.0.to_string();
    let sid = session.0.to_string();
    let valid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM session_containers WHERE session_id=? AND owner_id=? AND state!='Cleaned')")
        .bind(&sid).bind(&uid).fetch_one(&mut *tx).await?;
    ensure!(valid, "session.not_prepared");
    let old: Option<(Option<i64>, bool, bool)> = sqlx::query_as(
        "SELECT bytes,needs_review,admitted FROM session_storage_measurements WHERE session_id=? AND owner_id=?",
    ).bind(&sid).bind(&uid).fetch_optional(&mut *tx).await?;
    // Unrepresentable or unavailable truth is never recorded as zero.
    let measured = bytes.and_then(|n| i64::try_from(n).ok());
    let unknown = measured.is_none();
    let retained = measured.or_else(|| old.as_ref().and_then(|r| r.0));
    sqlx::query("INSERT INTO session_storage_measurements(session_id,owner_id,bytes,needs_review,measured_at) VALUES(?,?,?,?,unixepoch()) ON CONFLICT(session_id) DO UPDATE SET bytes=excluded.bytes,needs_review=excluded.needs_review,measured_at=excluded.measured_at")
        .bind(&sid).bind(&uid).bind(retained).bind(unknown).execute(&mut *tx).await?;
    let (quota, enabled): (i64, bool) =
        sqlx::query_as("SELECT max_storage_bytes,enabled FROM team_users WHERE user_id=?")
            .bind(&uid)
            .fetch_one(&mut *tx)
            .await?;
    let limit = u64::try_from(quota).ok().map(|n| n.min(platform_limit));
    let used = owner_storage_bytes(&mut tx, owner).await?;
    let admitted = enabled
        && !unknown_storage(&mut tx, owner).await?
        && limit.is_some_and(|limit| used <= limit);
    sqlx::query("UPDATE session_storage_measurements SET admitted=? WHERE session_id=?")
        .bind(admitted)
        .bind(&sid)
        .execute(&mut *tx)
        .await?;
    if !admitted {
        sqlx::query(
            "UPDATE session_containers SET needs_attention=1 WHERE session_id=? AND owner_id=?",
        )
        .bind(&sid)
        .bind(&uid)
        .execute(&mut *tx)
        .await?;
    }
    if old != Some((retained, unknown, admitted)) {
        let reason = if unknown {
            "workspace.storage_needs_review"
        } else if admitted {
            "workspace.storage_measured"
        } else {
            "workspace.quota_exceeded"
        };
        let mut event = TeamAuditEvent::new(None, reason)?;
        event.on_behalf_of_user_id = Some(uid);
        event.session_id = Some(sid);
        event.execution_status = Some(if admitted { "admitted" } else { "denied" }.into());
        super::append_team_audit_in_tx(&mut tx, &event).await?;
    }
    tx.commit().await?;
    Ok(admitted)
}
