use super::{
    history_store::{visible_message, VisibleMessage},
    SqliteRuntimeStateStore,
};
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use sqlx::{QueryBuilder, Row, Sqlite, SqliteConnection};
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;
use zen_agent_domain::*;

const CANDIDATES: usize = 200;
// Leave room for App reference handles and its final projection envelope.
const STORE_PAGE_BYTES: usize = HISTORY_SEARCH_BYTES - 2048;

pub(super) async fn search(
    store: &SqliteRuntimeStateStore,
    scope: &HistoryAccessScope,
    query: &HistorySearch,
) -> Result<HistorySearchPage> {
    query.validate()?;
    validate_scope(scope)?;
    ensure!(
        query
            .session_id
            .as_ref()
            .is_none_or(|id| scope.allowed_session_ids.contains(id)),
        "history.access_denied"
    );
    let literal = retrieval_fts_query(&query.query)
        .ok_or_else(|| anyhow::anyhow!("history.invalid_query"))?;
    ensure!(store.fts_recall_enabled, "history.fts_setup_needed");
    let mut tx = store.pool.begin().await?;
    let mut page = HistorySearchPage {
        hits: Vec::new(),
        next_cursor: None,
        complete: false,
        indexed_through: 0,
        incomplete_reason: Some("history.index_building".into()),
    };
    let meta=sqlx::query("SELECT m.active_generation,m.building_generation,p.last_queue_seq FROM history_index_metadata m LEFT JOIN history_projection_state p ON p.generation=m.active_generation WHERE m.singleton=1")
        .fetch_optional(&mut *tx).await?;
    let Some(meta) = meta else {
        return Ok(page);
    };
    let Some(generation) = meta.try_get::<Option<String>, _>("active_generation")? else {
        return Ok(page);
    };
    page.indexed_through = meta.try_get("last_queue_seq")?;
    let watermark: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(queue_seq),0) FROM history_event_queue")
            .fetch_one(&mut *tx)
            .await?;
    page.complete = page.indexed_through == watermark
        && meta
            .try_get::<Option<String>, _>("building_generation")?
            .is_none();
    page.incomplete_reason = (!page.complete).then(|| "history.index_lag".into());
    let binding = query_binding(scope, query)?;
    let offset = if let Some(cursor) = &query.cursor {
        let parts: Vec<_> = cursor.split(':').collect();
        ensure!(
            parts.len() == 4
                && parts[0] == generation
                && parts[1] == page.indexed_through.to_string()
                && parts[3] == binding,
            "history.cursor_stale"
        );
        let offset = parts[2]
            .parse::<usize>()
            .map_err(|_| anyhow::anyhow!("history.invalid_cursor"))?;
        ensure!(offset < CANDIDATES, "history.invalid_cursor");
        offset
    } else {
        0
    };
    authorize_connection(&mut tx, scope).await?;
    ensure!(
        session_authorized(&mut tx, scope, &scope.owner.session_id).await?,
        "history.access_denied"
    );
    let mut sql=QueryBuilder::<Sqlite>::new("SELECT substr(m.event_id,1,36) AS event_id,substr(m.session_id,1,36) AS session_id,m.sequence_no,substr(m.source_digest,1,64) AS source_digest FROM history_messages_fts_v2 JOIN history_messages m ON m.id=history_messages_fts_v2.rowid JOIN temp.history_allowed_sessions a ON a.session_id=m.session_id JOIN sessions s ON s.session_id=m.session_id WHERE history_messages_fts_v2 MATCH ");
    sql.push_bind(literal)
        .push(" AND m.generation=")
        .push_bind(&generation)
        .push(" AND s.workspace_id=")
        .push_bind(&scope.owner.workspace_id)
        .push(" AND (s.ingress_authority_restriction='local_capable' OR (s.owner_id!='00000000-0000-0000-0000-000000000000' AND s.ingress_authority_restriction IN ('restricted:remote_http','restricted:remote_sse')))");
    sql.push(" AND m.owner_id=")
        .push_bind(scope.owner.user_id.0.to_string())
        .push(" AND s.owner_id=")
        .push_bind(scope.owner.user_id.0.to_string())
        .push(" AND s.project_id IS ")
        .push_bind(scope.owner.project_id.map(|id| id.0.to_string()));
    if let Some(id) = &query.session_id {
        sql.push(" AND m.session_id=").push_bind(id.0.to_string());
    }
    if let Some(role) = &query.role {
        sql.push(" AND m.role=").push_bind(match role {
            HistoryRole::User => "user",
            HistoryRole::Assistant => "assistant",
        });
    }
    if let Some(after) = query.after {
        sql.push(" AND julianday(m.recorded_at)>=julianday(")
            .push_bind(after.format(&Rfc3339)?)
            .push(")");
    }
    if let Some(before) = query.before {
        sql.push(" AND julianday(m.recorded_at)<julianday(")
            .push_bind(before.format(&Rfc3339)?)
            .push(")");
    }
    sql.push(" ORDER BY bm25(history_messages_fts_v2),julianday(m.recorded_at) DESC,m.event_id LIMIT 200");
    let rows = sql
        .build()
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| anyhow::anyhow!("history.fts_setup_needed"))?;
    if rows.len() == CANDIDATES {
        incomplete(&mut page, "history.candidate_limit");
    }
    // A second, bounded authority pass occurs at the App return boundary.
    let mut materialized = HISTORY_SOURCE_PAGE_BYTES / 2;
    let mut next = offset;
    for (position, row) in rows.iter().enumerate().skip(offset) {
        if page.hits.len() >= usize::from(query.limit) {
            break;
        }
        let anchor = HistoryAnchor {
            session_id: SessionId(Uuid::parse_str(row.try_get::<&str, _>("session_id")?)?),
            event_id: RuntimeEventId(Uuid::parse_str(row.try_get::<&str, _>("event_id")?)?),
            sequence_no: row.try_get("sequence_no")?,
            source_digest: row.try_get("source_digest")?,
        };
        let source = match verified_source(&mut tx, &anchor, &mut materialized).await {
            Ok(source) => source,
            Err(error) => {
                if error.to_string() == "history.source_page_budget" {
                    incomplete(&mut page, "history.source_page_budget");
                    break;
                }
                incomplete(&mut page, "history.source_changed");
                next = position + 1;
                continue;
            }
        };
        // Mutable cache fields are never the authority for content or filtering.
        let role = if source.role == "assistant" {
            HistoryRole::Assistant
        } else {
            HistoryRole::User
        };
        let recorded_at = super::session_store::parse_timestamp(&source.recorded_at)?;
        if !matches_retrieval_query(&source.body, &query.query)
            || query.role.as_ref().is_some_and(|wanted| *wanted != role)
            || query.after.is_some_and(|after| recorded_at < after)
            || query.before.is_some_and(|before| recorded_at >= before)
        {
            next = position + 1;
            continue;
        }
        let (start, end) = excerpt_range(&source.body, &query.query);
        let hit = HistoryHit {
            message_id: format!("history:{}", anchor.event_id.0),
            anchor,
            role,
            recorded_at,
            excerpt: source.body[start..end].to_owned(),
            provenance: if source.has_turn {
                "recorded_turn"
            } else {
                "unknown_turn"
            }
            .into(),
            lineage: "unknown".into(),
            start_byte: start as u32,
            end_byte: end as u32,
            source_bytes: source.body.len() as u32,
        };
        page.hits.push(hit);
        if serde_json::to_vec(&page)?.len() > STORE_PAGE_BYTES {
            page.hits.pop();
            break;
        }
        next = position + 1;
    }
    if next < rows.len() {
        page.next_cursor = Some(format!(
            "{generation}:{}:{next}:{binding}",
            page.indexed_through
        ));
    }
    ensure!(
        serde_json::to_vec(&page)?.len() <= HISTORY_SEARCH_BYTES,
        "history.response_capacity_exceeded"
    );
    tx.commit().await?;
    Ok(page)
}

fn incomplete(page: &mut HistorySearchPage, reason: &str) {
    page.complete = false;
    page.incomplete_reason = Some(reason.into());
}

pub(super) async fn session_authorized(
    conn: &mut SqliteConnection,
    scope: &HistoryAccessScope,
    id: &SessionId,
) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sessions s WHERE s.session_id=?1 AND s.workspace_id=?2 AND s.owner_id=?3 AND s.project_id IS ?4 AND (s.ingress_authority_restriction='local_capable' OR (s.owner_id!='00000000-0000-0000-0000-000000000000' AND s.ingress_authority_restriction IN ('restricted:remote_http','restricted:remote_sse'))) AND (s.owner_id='00000000-0000-0000-0000-000000000000' OR EXISTS(SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1)) AND (s.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)))").bind(id.0.to_string()).bind(&scope.owner.workspace_id).bind(scope.owner.user_id.0.to_string()).bind(scope.owner.project_id.map(|id|id.0.to_string())).fetch_one(conn).await?)
}
pub(super) fn validate_scope(scope: &HistoryAccessScope) -> Result<()> {
    ensure!(
        !scope.allowed_session_ids.is_empty()
            && scope.allowed_session_ids.len() <= HISTORY_SESSION_LIMIT
            && scope.allowed_session_ids.contains(&scope.owner.session_id),
        "history.access_denied"
    );
    Ok(())
}
pub(super) async fn authorize_connection(
    conn: &mut SqliteConnection,
    scope: &HistoryAccessScope,
) -> Result<()> {
    sqlx::query(
        "CREATE TEMP TABLE IF NOT EXISTS history_allowed_sessions(session_id TEXT PRIMARY KEY)",
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM temp.history_allowed_sessions")
        .execute(&mut *conn)
        .await?;
    for ids in scope.allowed_session_ids.chunks(128) {
        let mut sql = QueryBuilder::<Sqlite>::new(
            "INSERT OR IGNORE INTO temp.history_allowed_sessions(session_id) ",
        );
        sql.push_values(ids, |mut row, id| {
            row.push_bind(id.0.to_string());
        });
        sql.build().execute(&mut *conn).await?;
    }
    Ok(())
}

/// Re-read bounded authoritative payloads; never return a cached projection body.
pub(super) async fn verified_source(
    conn: &mut SqliteConnection,
    anchor: &HistoryAnchor,
    materialized: &mut usize,
) -> Result<VisibleMessage> {
    let metadata=sqlx::query("SELECT length(CAST(payload_json AS BLOB)) AS bytes, (length(event_id)=36 AND length(session_id)=36 AND length(event_kind)<=64 AND length(recorded_at)<=128) AS header_valid FROM runtime_events WHERE event_id=?1 AND session_id=?2 AND sequence_no=?3")
        .bind(anchor.event_id.0.to_string()).bind(anchor.session_id.0.to_string()).bind(anchor.sequence_no).fetch_optional(&mut *conn).await?
        .ok_or_else(||anyhow::anyhow!("history.source_changed"))?;
    let bytes = usize::try_from(metadata.try_get::<i64, _>("bytes")?)?;
    ensure!(
        metadata.try_get::<bool, _>("header_valid")? && bytes <= HISTORY_SOURCE_BYTES,
        "history.source_unavailable"
    );
    ensure!(
        *materialized + bytes <= HISTORY_SOURCE_PAGE_BYTES,
        "history.source_page_budget"
    );
    *materialized += bytes;
    let row=sqlx::query("SELECT event_id,session_id,sequence_no,event_kind,payload_json,recorded_at FROM runtime_events WHERE event_id=?")
        .bind(anchor.event_id.0.to_string()).fetch_one(conn).await?;
    let source = visible_message(&row).map_err(|code| anyhow::anyhow!(code))?;
    ensure!(
        source.source_digest == anchor.source_digest,
        "history.source_changed"
    );
    Ok(source)
}

fn query_binding(scope: &HistoryAccessScope, query: &HistorySearch) -> Result<String> {
    let mut query = query.clone();
    query.cursor = None;
    let encoded = serde_json::to_vec(&(
        RETRIEVAL_QUERY_REVISION,
        scope.owner.user_id.0,
        scope.owner.project_id.map(|id| id.0),
        scope.owner.workspace_id.as_str(),
        scope.owner.session_id.0,
        scope.owner.task_id.as_str(),
        scope.owner.turn_id.as_str(),
        scope.owner.authorization_digest.as_str(),
        &scope.allowed_session_ids,
        query,
    ))?;
    Ok(format!("{:x}", Sha256::digest(encoded)))
}

fn excerpt_range(body: &str, query: &str) -> (usize, usize) {
    let mut normalized = String::new();
    let mut map = Vec::new();
    for (offset, ch) in body.char_indices() {
        let folded = normalize_retrieval_text(&ch.to_string());
        let start = normalized.len();
        normalized.push_str(&folded);
        map.push((start, normalized.len(), offset, offset + ch.len_utf8()));
    }
    let mut first = None;
    for fragment in retrieval_query_fragments(query) {
        for (start, _) in normalized.match_indices(&fragment) {
            let end = start + fragment.len();
            let word =
                |c: char| !is_retrieval_cjk(c) && (c.is_alphanumeric() || matches!(c, '_' | '-'));
            if !fragment.chars().all(is_retrieval_cjk)
                && (normalized[..start].chars().next_back().is_some_and(word)
                    || normalized[end..].chars().next().is_some_and(word))
            {
                continue;
            }
            let original = map
                .iter()
                .find(|item| item.0 <= start && start < item.1)
                .map(|item| item.2)
                .unwrap_or(0);
            first = Some(first.map_or(original, |old: usize| old.min(original)));
            break;
        }
    }
    let mut start = first.unwrap_or(0).saturating_sub(128);
    while !body.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (start + 512).min(body.len());
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    (start, end)
}
