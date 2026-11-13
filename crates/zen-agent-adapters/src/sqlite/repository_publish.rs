//! Candidate bytes are platform-owned. This table is content/state metadata,
//! not another approval ledger; only M0 consumption may create a publish intent.
use super::{repository, SqliteRuntimeStateStore};
use anyhow::{ensure, Result};
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection};
use zen_agent_domain::*;

fn record(row: &SqliteRow) -> Result<RepositoryCandidateRecord> {
    Ok(RepositoryCandidateRecord {
        candidate: serde_json::from_str(row.try_get("body")?)?,
        state: row.try_get("state")?,
        reserved_bytes: u64::try_from(row.try_get::<i64, _>("bytes")?)?,
        approval_request_id: row.try_get("approval_request_id")?,
    })
}

pub(super) async fn capacity(conn: &mut SqliteConnection) -> Result<()> {
    let count:i64=sqlx::query_scalar("SELECT (SELECT count(*) FROM session_repository_preparations WHERE state IN ('Fetching','Uncertain'))+(SELECT count(*) FROM repository_publish_candidates WHERE state IN ('Preparing','Publishing','InFlight','Uncertain'))").fetch_one(conn).await?;
    ensure!(count < 2, "repository.transfer_capacity");
    Ok(())
}

async fn validate(
    conn: &mut SqliteConnection,
    c: &RepositoryPublishCandidate,
    now: i64,
) -> Result<()> {
    ensure!(c.expires_at > now, "repository.candidate_expired");
    let project = repository::scope(conn, &c.owner_id, &c.workspace_id).await?;
    if let Some(project) = project {
        let role: String = sqlx::query_scalar(
            "SELECT project_role FROM team_project_members WHERE project_id=? AND user_id=?",
        )
        .bind(project.0.to_string())
        .bind(c.owner_id.0.to_string())
        .fetch_one(&mut *conn)
        .await?;
        ensure!(
            matches!(
                ProjectRole::from_persistence(&role)?,
                ProjectRole::Maintainer | ProjectRole::Developer
            ),
            "repository.publish_forbidden"
        );
    }
    let body:Option<String>=sqlx::query_scalar("SELECT body FROM repository_bindings WHERE workspace_id=? AND owner_id=? AND active=1 AND binding_id=? AND binding_version=?")
        .bind(&c.workspace_id.0).bind(c.owner_id.0.to_string()).bind(c.binding.binding_id.0.to_string()).bind(i64::try_from(c.binding.binding_version)?).fetch_optional(&mut *conn).await?;
    let current: RepositoryBinding =
        serde_json::from_str(&body.ok_or_else(|| anyhow::anyhow!("repository.binding_changed"))?)?;
    ensure!(
        current == c.binding
            && current.publish_enabled
            && current.owner_id == c.owner_id
            && current.workspace_id == c.workspace_id
            && current.project_id == project,
        "repository.binding_changed"
    );
    let credential = repository::scoped_credential(
        conn,
        &c.owner_id,
        project.as_ref(),
        &c.binding.credential_id,
    )
    .await?;
    ensure!(
        credential.credential_version == c.credential_version,
        "repository.credential_changed"
    );
    ensure!(
        c.branch == format!("refs/heads/zen/{}/{}", c.owner_id.0, c.session_id.0)
            && c.branch != current.default_ref
            && valid_repository_ref(&c.branch),
        "repository.target_forbidden"
    );
    let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sessions s JOIN session_repository_preparations r ON r.session_id=s.session_id JOIN session_containers x ON x.session_id=s.session_id WHERE s.session_id=? AND s.owner_id=? AND s.workspace_id=? AND s.repository_binding_id=? AND s.repository_binding_version=? AND s.base_sha=? AND r.credential_version=? AND r.state='Ready' AND x.state!='Cleaned')")
        .bind(c.session_id.0.to_string()).bind(c.owner_id.0.to_string()).bind(&c.workspace_id.0).bind(c.binding.binding_id.0.to_string()).bind(i64::try_from(c.binding.binding_version)?).bind(&c.base_sha).bind(i64::try_from(c.credential_version)?).fetch_one(conn).await?;
    ensure!(valid, "repository.session_changed");
    Ok(())
}

pub(super) async fn begin(
    store: &SqliteRuntimeStateStore,
    owner: &UserId,
    session: &SessionId,
    sha: &str,
    reserve: u64,
    limit: u64,
    now: i64,
) -> Result<RepositoryCandidateRecord> {
    ensure!(valid_repository_sha(sha), "repository.invalid_commit");
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let row=sqlx::query("SELECT s.workspace_id,s.base_sha,r.binding_json,r.credential_version FROM sessions s JOIN session_repository_preparations r ON r.session_id=s.session_id JOIN session_containers x ON x.session_id=s.session_id WHERE s.session_id=? AND s.owner_id=? AND x.state='Ready' AND r.state='Ready'")
        .bind(session.0.to_string()).bind(owner.0.to_string()).fetch_optional(&mut *tx).await?.ok_or_else(||anyhow::anyhow!("repository.not_bound"))?;
    let candidate = RepositoryPublishCandidate {
        candidate_id: uuid::Uuid::new_v4().to_string(),
        owner_id: *owner,
        workspace_id: WorkspaceId(row.try_get("workspace_id")?),
        session_id: session.clone(),
        binding: serde_json::from_str(row.try_get("binding_json")?)?,
        credential_version: u64::try_from(row.try_get::<i64, _>("credential_version")?)?,
        base_sha: row.try_get("base_sha")?,
        head_sha: sha.into(),
        branch: format!("refs/heads/zen/{}/{}", owner.0, session.0),
        expected_remote_sha: None,
        bundle_hash: String::new(),
        size: 0,
        summary: String::new(),
        expires_at: now
            .checked_add(1800)
            .ok_or_else(|| anyhow::anyhow!("repository.invalid_time"))?,
    };
    validate(&mut tx, &candidate, now).await?;
    capacity(&mut tx).await?;
    let used:i64=sqlx::query_scalar("SELECT COALESCE((SELECT SUM(v.size) FROM workspace_file_versions v JOIN workspace_files f ON f.file_id=v.file_id WHERE f.owner_id=?1),0)+COALESCE((SELECT SUM(size) FROM workspace_artifacts WHERE owner_id=?1),0)+COALESCE((SELECT SUM(size) FROM workspace_file_reservations WHERE owner_id=?1),0)+COALESCE((SELECT SUM(i.size) FROM session_input_snapshots i JOIN session_containers x ON x.session_id=i.session_id WHERE x.owner_id=?1 AND x.state!='Cleaned'),0)+COALESCE((SELECT SUM(size) FROM session_repository_preparations WHERE owner_id=?1),0)+COALESCE((SELECT SUM(bytes) FROM repository_publish_candidates WHERE owner_id=?1),0)")
        .bind(owner.0.to_string()).fetch_one(&mut *tx).await?;
    ensure!(
        reserve > 0
            && reserve <= i64::MAX as u64
            && (used as u64)
                .checked_add(reserve)
                .is_some_and(|n| n <= limit),
        "workspace.quota_exceeded"
    );
    sqlx::query("INSERT INTO repository_publish_candidates(candidate_id,owner_id,session_id,body,expires_at,state,bytes) VALUES(?,?,?,?,?,'Preparing',?)")
        .bind(&candidate.candidate_id).bind(owner.0.to_string()).bind(session.0.to_string()).bind(serde_json::to_string(&candidate)?).bind(candidate.expires_at).bind(reserve as i64).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(RepositoryCandidateRecord {
        candidate,
        state: "Preparing".into(),
        reserved_bytes: reserve,
        approval_request_id: None,
    })
}

pub(super) async fn get(
    store: &SqliteRuntimeStateStore,
    owner: &UserId,
    id: &str,
) -> Result<Option<RepositoryCandidateRecord>> {
    sqlx::query("SELECT * FROM repository_publish_candidates WHERE candidate_id=? AND owner_id=?")
        .bind(id)
        .bind(owner.0.to_string())
        .fetch_optional(&store.pool)
        .await?
        .as_ref()
        .map(record)
        .transpose()
}

pub(super) async fn finish(
    store: &SqliteRuntimeStateStore,
    c: &RepositoryPublishCandidate,
) -> Result<()> {
    ensure!(
        c.bundle_hash.len() == 64
            && c.bundle_hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && c.size > 0
            && c.summary.len() <= 1024
            && !c.summary.chars().any(|v| v.is_control() && v != '\n')
            && c.expected_remote_sha
                .as_deref()
                .is_none_or(valid_repository_sha),
        "repository.invalid_candidate"
    );
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    validate(&mut tx, c, time::OffsetDateTime::now_utc().unix_timestamp()).await?;
    let row=sqlx::query("SELECT * FROM repository_publish_candidates WHERE candidate_id=? AND owner_id=? AND state='Preparing' AND expires_at>unixepoch()")
        .bind(&c.candidate_id).bind(c.owner_id.0.to_string()).fetch_optional(&mut *tx).await?.ok_or_else(||anyhow::anyhow!("repository.candidate_changed"))?;
    let old = record(&row)?;
    let mut expected = old.candidate;
    expected.bundle_hash = c.bundle_hash.clone();
    expected.size = c.size;
    expected.summary = c.summary.clone();
    expected.expected_remote_sha = c.expected_remote_sha.clone();
    ensure!(
        expected == *c && c.size <= old.reserved_bytes,
        "repository.candidate_changed"
    );
    sqlx::query(
        "UPDATE repository_publish_candidates SET body=?,state='Ready' WHERE candidate_id=?",
    )
    .bind(serde_json::to_string(c)?)
    .bind(&c.candidate_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Called inside M0's existing BEGIN IMMEDIATE, after Once consumption. Any
/// validation error rolls back both the approval consumption and this intent.
pub(super) async fn consume(
    conn: &mut SqliteConnection,
    request_id: &ScopedApprovalRequestId,
    input: &PolicyToolReplayInput,
    now: i64,
) -> Result<()> {
    let tool: String =
        sqlx::query_scalar("SELECT tool_name FROM scoped_approval_requests_v1 WHERE request_id=?")
            .bind(request_id.to_string())
            .fetch_one(&mut *conn)
            .await?;
    if tool != "repository.publish_branch" {
        return Ok(());
    }
    let input_json: serde_json::Value = serde_json::from_str(&input.input_json)?;
    let sealed: RepositoryPublishCandidate = serde_json::from_value(
        input_json
            .get("__zen_repository_binding")
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("repository.candidate_not_sealed"))?,
    )?;
    ensure!(
        input_json["arguments"] == serde_json::json!({"candidate_id":sealed.candidate_id})
            && input.workspace_id == sealed.workspace_id.0,
        "repository.candidate_changed"
    );
    let row=sqlx::query("SELECT c.* FROM repository_publish_candidates c JOIN scoped_approval_requests_v1 r ON r.request_id=? WHERE c.candidate_id=? AND c.state='Ready' AND c.expires_at>? AND r.session_id=c.session_id")
        .bind(request_id.to_string()).bind(&sealed.candidate_id).bind(now).fetch_optional(&mut *conn).await?.ok_or_else(||anyhow::anyhow!("repository.candidate_unavailable"))?;
    ensure!(
        record(&row)?.candidate == sealed,
        "repository.candidate_changed"
    );
    validate(conn, &sealed, now).await?;
    capacity(conn).await?;
    sqlx::query("UPDATE repository_publish_candidates SET state='Publishing',approval_request_id=? WHERE candidate_id=? AND state='Ready'").bind(request_id.to_string()).bind(&sealed.candidate_id).execute(conn).await?;
    Ok(())
}

pub(super) async fn claim(
    store: &SqliteRuntimeStateStore,
    owner: &UserId,
    id: &str,
    now: i64,
) -> Result<RepositoryCandidateRecord> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let row=sqlx::query("SELECT c.* FROM repository_publish_candidates c JOIN scoped_approval_requests_v1 r ON r.request_id=c.approval_request_id WHERE c.candidate_id=? AND c.owner_id=? AND c.state='Publishing' AND r.lifecycle_state='CONSUMED' AND r.tool_name='repository.publish_branch' AND c.expires_at>?")
        .bind(id).bind(owner.0.to_string()).bind(now).fetch_optional(&mut *tx).await?.ok_or_else(||anyhow::anyhow!("repository.publish_not_authorized"))?;
    let mut result = record(&row)?;
    validate(&mut tx, &result.candidate, now).await?;
    sqlx::query("UPDATE repository_publish_candidates SET state='InFlight' WHERE candidate_id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    result.state = "InFlight".into();
    Ok(result)
}

pub(super) async fn settle(
    store: &SqliteRuntimeStateStore,
    owner: &UserId,
    id: &str,
    state: &str,
    cleaned: bool,
    bytes: u64,
) -> Result<()> {
    ensure!(
        matches!(
            state,
            "Published" | "RemoteConflict" | "NeedsAttention" | "Failed" | "Expired"
        ),
        "repository.invalid_state"
    );
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query(
        "SELECT * FROM repository_publish_candidates WHERE candidate_id=? AND owner_id=?",
    )
    .bind(id)
    .bind(owner.0.to_string())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| anyhow::anyhow!("repository.candidate_unavailable"))?;
    let old = record(&row)?;
    ensure!(bytes <= old.reserved_bytes, "workspace.quota_exceeded");
    if state == "Expired" {
        ensure!(
            cleaned
                && !matches!(old.state.as_str(), "Publishing" | "InFlight" | "Uncertain")
                && old.candidate.expires_at <= time::OffsetDateTime::now_utc().unix_timestamp(),
            "repository.publish_in_flight"
        );
    } else {
        ensure!(
            matches!(
                old.state.as_str(),
                "Preparing" | "Publishing" | "InFlight" | "Uncertain"
            ),
            "repository.candidate_settled"
        );
    }
    let next = if !cleaned {
        "Uncertain"
    } else if state == "Expired" && old.state == "NeedsAttention" {
        "NeedsAttention"
    } else {
        state
    };
    sqlx::query("UPDATE repository_publish_candidates SET state=?,bytes=CASE WHEN ? THEN ? ELSE bytes END WHERE candidate_id=?")
        .bind(next).bind(cleaned).bind(i64::try_from(bytes)?).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub(super) async fn pending(
    store: &SqliteRuntimeStateStore,
    now: i64,
) -> Result<Vec<RepositoryCandidateRecord>> {
    sqlx::query("SELECT * FROM repository_publish_candidates WHERE state IN ('Preparing','Publishing','InFlight','Uncertain') OR (expires_at<=? AND bytes>0) ORDER BY candidate_id")
        .bind(now).fetch_all(&store.pool).await?.iter().map(record).collect()
}
