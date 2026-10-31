use super::{
    history_search::{validate_scope, verified_source},
    history_store::VisibleMessage,
    SqliteRuntimeStateStore,
};
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::*;

// Leave room for the App envelope, opaque cursor and guard failure metadata.
const PAGE_BYTES: usize = HISTORY_READ_BYTES - 4096;
const COLUMNS: &str =
    "substr(event_id,1,36) AS event_id,sequence_no,substr(source_digest,1,64) AS source_digest";

pub(super) async fn read(
    store: &SqliteRuntimeStateStore,
    scope: &HistoryAccessScope,
    anchor: &HistoryAnchor,
    before: u8,
    after: u8,
    cursor: Option<&str>,
) -> Result<HistoryReadPage> {
    validate_scope(scope)?;
    ensure!(before <= 10 && after <= 10, "history.invalid_neighbors");
    ensure!(
        scope.allowed_session_ids.contains(&anchor.session_id),
        "history.access_denied"
    );
    ensure!(
        anchor.source_digest.len() == 64
            && anchor.source_digest.bytes().all(|b| b.is_ascii_hexdigit()),
        "history.invalid_reference"
    );
    let mut tx = store.pool.begin().await?;
    let allowed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sessions WHERE session_id=? AND workspace_id=? AND ingress_authority_restriction='local_capable')")
        .bind(anchor.session_id.0.to_string()).bind(&scope.owner.workspace_id).fetch_one(&mut *tx).await?;
    ensure!(allowed, "history.access_denied");
    let meta = sqlx::query("SELECT m.active_generation,p.last_queue_seq FROM history_index_metadata m JOIN history_projection_state p ON p.generation=m.active_generation WHERE m.singleton=1")
        .fetch_optional(&mut *tx).await?.ok_or_else(||anyhow::anyhow!("history.read_setup_needed"))?;
    let generation: String = meta.try_get("active_generation")?;
    let watermark: i64 = meta.try_get("last_queue_seq")?;
    let indexed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM history_messages WHERE generation=? AND event_id=? AND session_id=? AND sequence_no=? AND source_digest=?)")
        .bind(&generation).bind(anchor.event_id.0.to_string()).bind(anchor.session_id.0.to_string())
        .bind(anchor.sequence_no).bind(&anchor.source_digest).fetch_one(&mut *tx).await?;
    ensure!(indexed, "history.source_changed");
    let mut window = Vec::new();
    for (operator, direction, limit) in [("<", "DESC", before), (">", "ASC", after)] {
        // SQL fragments are fixed program constants. Identity and bounds bind.
        let sql = format!("SELECT {COLUMNS} FROM history_messages WHERE generation=? AND session_id=? AND sequence_no {operator} ? ORDER BY sequence_no {direction},event_id LIMIT ?");
        let rows = sqlx::query(&sql)
            .bind(&generation)
            .bind(anchor.session_id.0.to_string())
            .bind(anchor.sequence_no)
            .bind(i64::from(limit))
            .fetch_all(&mut *tx)
            .await?;
        let mut neighbors = Vec::new();
        for row in rows {
            neighbors.push(HistoryAnchor {
                session_id: anchor.session_id.clone(),
                event_id: RuntimeEventId(Uuid::parse_str(row.try_get("event_id")?)?),
                sequence_no: row.try_get("sequence_no")?,
                source_digest: row.try_get("source_digest")?,
            });
        }
        if operator == "<" {
            neighbors.reverse();
            window.extend(neighbors);
            window.push(anchor.clone());
        } else {
            window.extend(neighbors);
        }
    }
    let binding = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(
            (
                &scope.owner.workspace_id,
                &scope.owner.session_id,
                &scope.owner.task_id,
                &scope.owner.turn_id,
                &scope.owner.authorization_digest
            ),
            &scope.allowed_session_ids,
            anchor,
            before,
            after,
            &window,
        ))?)
    );
    let (mut position, mut offset) = if let Some(cursor) = cursor {
        ensure!(cursor.len() <= 256, "history.invalid_cursor");
        let parts: Vec<_> = cursor.split(':').collect();
        ensure!(
            parts.len() == 5
                && parts[0] == generation
                && parts[1] == watermark.to_string()
                && parts[4] == binding,
            "history.cursor_stale"
        );
        (
            parts[2]
                .parse::<usize>()
                .map_err(|_| anyhow::anyhow!("history.invalid_cursor"))?,
            parts[3]
                .parse::<usize>()
                .map_err(|_| anyhow::anyhow!("history.invalid_cursor"))?,
        )
    } else {
        (0, 0)
    };
    ensure!(
        position < window.len() && offset < HISTORY_SOURCE_BYTES,
        "history.invalid_cursor"
    );
    let mut materialized = 0;
    let center = verified_source(&mut tx, anchor, &mut materialized).await?;
    let mut page = HistoryReadPage {
        messages: Vec::new(),
        next_cursor: None,
        truncated: false,
        unavailable_count: 0,
        unavailable_sources: Vec::new(),
        sources: vec![receipt(anchor, &center)],
        continuation: None,
    };
    while position < window.len() {
        let current = &window[position];
        let neighbor;
        let source = if current == anchor {
            &center
        } else {
            neighbor = match verified_source(&mut tx, current, &mut materialized).await {
                Ok(source) => source,
                Err(error) if error.to_string() == "history.source_page_budget" => break,
                Err(error) => {
                    let reason = match error.to_string().as_str() {
                        "history.sensitive_source" => "history.sensitive_source",
                        "history.source_changed" => "history.source_changed",
                        _ => "history.source_unavailable",
                    };
                    page.unavailable_sources.push(HistoryUnavailableSource {
                        anchor: current.clone(),
                        reason_code: reason.into(),
                    });
                    page.unavailable_count += 1;
                    if serde_json::to_vec(&page)?.len() > PAGE_BYTES {
                        page.unavailable_sources.pop();
                        page.unavailable_count -= 1;
                        break;
                    }
                    position += 1;
                    offset = 0;
                    continue;
                }
            };
            &neighbor
        };
        ensure!(
            offset < source.body.len() && source.body.is_char_boundary(offset),
            "history.invalid_cursor"
        );
        let mut end = (offset + HISTORY_MESSAGE_BYTES).min(source.body.len());
        while !source.body.is_char_boundary(end) {
            end -= 1;
        }
        page.messages.push(hit(current, source, offset, end)?);
        let boundaries: Vec<_> = source.body[offset..end]
            .char_indices()
            .map(|(i, _)| offset + i)
            .chain(std::iter::once(end))
            .collect();
        let (mut lo, mut hi) = (0, boundaries.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let hit = page.messages.last_mut().unwrap();
            hit.end_byte = boundaries[mid] as u32;
            hit.excerpt = source.body[offset..boundaries[mid]].into();
            if serde_json::to_vec(&page)?.len() <= PAGE_BYTES {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        end = boundaries[lo];
        if end == offset {
            page.messages.pop();
            break;
        }
        let hit = page.messages.last_mut().unwrap();
        hit.end_byte = end as u32;
        hit.excerpt = source.body[offset..end].into();
        if current != anchor {
            page.sources.push(receipt(current, source));
        }
        if end < source.body.len() {
            offset = end;
            break;
        }
        position += 1;
        offset = 0;
    }
    if position < window.len() {
        ensure!(
            !page.messages.is_empty() || page.unavailable_count > 0,
            "history.source_page_budget"
        );
        page.next_cursor = Some(format!(
            "{generation}:{watermark}:{position}:{offset}:{binding}"
        ));
        if offset > 0 {
            page.continuation = Some(HistoryReadContinuation {
                event_id: window[position].event_id.clone(),
                skip_cursor: (position + 1 < window.len())
                    .then(|| format!("{generation}:{watermark}:{}:0:{binding}", position + 1)),
            });
        }
        page.truncated = true;
    }
    ensure!(
        materialized <= HISTORY_SOURCE_PAGE_BYTES
            && serde_json::to_vec(&page)?.len() <= HISTORY_READ_BYTES,
        "history.response_capacity_exceeded"
    );
    tx.commit().await?;
    Ok(page)
}

fn receipt(anchor: &HistoryAnchor, source: &VisibleMessage) -> HistorySourceContent {
    HistorySourceContent {
        anchor: anchor.clone(),
        content: source.body.clone(),
        event_kind: source.event_kind.clone(),
        recorded_at: source.recorded_at.clone(),
        payload_json: source.payload_json.clone(),
    }
}
fn hit(
    anchor: &HistoryAnchor,
    source: &VisibleMessage,
    start: usize,
    end: usize,
) -> Result<HistoryHit> {
    Ok(HistoryHit {
        anchor: anchor.clone(),
        message_id: format!("history:{}", anchor.event_id.0),
        role: if source.role == "assistant" {
            HistoryRole::Assistant
        } else {
            HistoryRole::User
        },
        recorded_at: super::session_store::parse_timestamp(&source.recorded_at)?,
        excerpt: source.body[start..end].into(),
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
    })
}
