use anyhow::{ensure, Result};
use sqlx::{Row, SqlitePool};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::*;

pub(super) async fn usage(
    pool: &SqlitePool,
    q: &KnowledgeUsageQuery,
) -> Result<KnowledgeUsageReport> {
    let end = OffsetDateTime::now_utc();
    let mut tx = pool.begin().await?;
    let retention: i64 = sqlx::query_scalar(
        "SELECT retention_days FROM knowledge_feedback_retention WHERE scope=''",
    )
    .fetch_one(&mut *tx)
    .await?;
    let start = end - Duration::days(i64::from(q.days).min(retention));
    let uses = sqlx::query(
        r#"SELECT COUNT(*) AS samples,
        COALESCE(SUM(u.kind='SearchCompleted'),0) AS searches,
        COALESCE(SUM(u.kind='SearchCompleted' AND s.result_count=0 AND s.failed=0),0) AS no_results,
        COALESCE(SUM(u.kind='SearchCompleted' AND s.failed=1),0) AS search_failed,
        COALESCE(SUM(u.kind='FetchSucceeded'),0) AS fetched,
        COALESCE(SUM(u.kind='FetchFailed'),0) AS fetch_failed,
        COALESCE(SUM(u.kind='ConsumedByModel'),0) AS consumed,
        COALESCE(SUM(u.kind='CitedInFinal'),0) AS cited
        FROM knowledge_use_events u JOIN knowledge_search_runs s USING(search_id)
        WHERE s.workspace_id=? AND u.recorded_at>=? AND u.recorded_at<=? AND u.expires_at>?"#,
    )
    .bind(&q.workspace_id)
    .bind(start.unix_timestamp())
    .bind(end.unix_timestamp())
    .bind(end.unix_timestamp())
    .fetch_one(&mut *tx)
    .await?;
    let labels = sqlx::query(
        r#"SELECT COUNT(*) AS samples,
        COALESCE(SUM(f.origin='UserFeedback' AND f.label='useful'),0) AS useful,
        COALESCE(SUM(f.origin='UserFeedback' AND f.label='not-useful'),0) AS not_useful,
        COALESCE(SUM(f.origin='UserFeedback' AND f.label='incorrect'),0) AS incorrect,
        COALESCE(SUM(f.origin='UserFeedback' AND f.label='outdated'),0) AS outdated,
        COALESCE(SUM(f.origin='AgentObservation'),0) AS agent
        FROM knowledge_feedback f JOIN knowledge_search_runs s USING(search_id)
        WHERE s.workspace_id=? AND f.recorded_at>=? AND f.recorded_at<=? AND f.expires_at>?"#,
    )
    .bind(&q.workspace_id)
    .bind(start.unix_timestamp())
    .bind(end.unix_timestamp())
    .bind(end.unix_timestamp())
    .fetch_one(&mut *tx)
    .await?;
    let rows=sqlx::query(r#"SELECT source_id,content_version,COUNT(*) AS samples,
        SUM(fetched) AS fetched,SUM(consumed) AS consumed,SUM(cited) AS cited,
        SUM(incorrect) AS incorrect,SUM(outdated) AS outdated,SUM(agent) AS agent
        FROM (
            SELECT u.source_id,u.content_version,u.kind='FetchSucceeded' AS fetched,u.kind='ConsumedByModel' AS consumed,u.kind='CitedInFinal' AS cited,0 AS incorrect,0 AS outdated,0 AS agent
            FROM knowledge_use_events u JOIN knowledge_search_runs s USING(search_id)
            WHERE s.workspace_id=?1 AND u.recorded_at>=?2 AND u.recorded_at<=?3 AND u.expires_at>?3 AND u.source_id IS NOT NULL
            UNION ALL
            SELECT f.source_id,f.content_version,0,0,0,f.origin='UserFeedback' AND f.label='incorrect',f.origin='UserFeedback' AND f.label='outdated',f.origin='AgentObservation'
            FROM knowledge_feedback f JOIN knowledge_search_runs s USING(search_id)
            WHERE s.workspace_id=?1 AND f.recorded_at>=?2 AND f.recorded_at<=?3 AND f.expires_at>?3 AND f.source_id IS NOT NULL
        ) GROUP BY source_id,content_version ORDER BY samples DESC,source_id,content_version LIMIT 21"#)
        .bind(&q.workspace_id).bind(start.unix_timestamp()).bind(end.unix_timestamp()).fetch_all(&mut *tx).await?;
    let truncated = rows.len() > 20;
    let mut sources = Vec::new();
    for row in rows.into_iter().take(20) {
        let version: String = row.try_get("content_version")?;
        sources.push(KnowledgeSourceUsage {
            source_id: row.try_get("source_id")?,
            content_version: (!version.is_empty()).then_some(version),
            fetched: row.try_get::<i64, _>("fetched")? as u64,
            consumed: row.try_get::<i64, _>("consumed")? as u64,
            cited: row.try_get::<i64, _>("cited")? as u64,
            user_incorrect: row.try_get::<i64, _>("incorrect")? as u64,
            user_outdated: row.try_get::<i64, _>("outdated")? as u64,
            agent_observations: row.try_get::<i64, _>("agent")? as u64,
            sample_count: row.try_get::<i64, _>("samples")? as u64,
        });
    }
    let dropped: i64 = sqlx::query_scalar(
        "SELECT COALESCE((SELECT dropped_count FROM knowledge_feedback_retention WHERE scope=?),0)",
    )
    .bind(&q.workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    let report = KnowledgeUsageReport {
        days: q.days,
        window_start: start,
        window_end: end,
        searches: uses.try_get::<i64, _>("searches")? as u64,
        no_results: uses.try_get::<i64, _>("no_results")? as u64,
        search_failed: uses.try_get::<i64, _>("search_failed")? as u64,
        fetched: uses.try_get::<i64, _>("fetched")? as u64,
        fetch_failed: uses.try_get::<i64, _>("fetch_failed")? as u64,
        consumed: uses.try_get::<i64, _>("consumed")? as u64,
        cited: uses.try_get::<i64, _>("cited")? as u64,
        user_useful: labels.try_get::<i64, _>("useful")? as u64,
        user_not_useful: labels.try_get::<i64, _>("not_useful")? as u64,
        user_incorrect: labels.try_get::<i64, _>("incorrect")? as u64,
        user_outdated: labels.try_get::<i64, _>("outdated")? as u64,
        agent_observations: labels.try_get::<i64, _>("agent")? as u64,
        sample_count: (uses.try_get::<i64, _>("samples")? + labels.try_get::<i64, _>("samples")?)
            as u64,
        dropped_count: dropped as u64,
        dropped_count_complete: sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM knowledge_feedback_retention WHERE scope=?)",
        )
        .bind(&q.workspace_id)
        .fetch_one(&mut *tx)
        .await?,
        sources,
        sources_truncated: truncated,
    };
    ensure!(
        serde_json::to_vec(&report)?.len() <= KNOWLEDGE_USAGE_MAX_BYTES,
        "knowledge.feedback_report_capacity_exceeded"
    );
    tx.commit().await?;
    Ok(report)
}
