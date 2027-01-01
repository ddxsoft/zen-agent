use std::collections::{HashMap, HashSet};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::{QueryBuilder, Row, Sqlite};
use uuid::Uuid;
use zen_agent_domain::{RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId};
use zen_agent_ports::{
    LatestSubmittedSkillTurn, RuntimeEventReplayMetadata, RuntimeEventStorePort,
    SessionRuntimeEventSummary, SkillTurnEvidencePage, SkillTurnEvidenceQuery,
};

use super::session_store::parse_timestamp;
use super::SqliteRuntimeStateStore;

// Shared verbatim by the partial expression index and the lookup. A corrupt
// payload might hide a duplicate. Index it under an impossible key so reads
// include it without decoding oversized bodies or scanning prior attempts.
// Removing a key must leave no second member: SQLite and serde_json prefer
// different occurrences of a duplicate key. Missing legacy keys remain NULL.
const ATTEMPT_KINDS: &str =
    "event_kind IN ('ModelCallStarted','ContextFinalGuardEvaluated','ProviderUsageRecorded')";
const ATTEMPT_KEY: &str = r#"CASE
    WHEN length(CAST(payload_json AS BLOB)) > 131072 THEN ''
    WHEN NOT json_valid(payload_json) THEN ''
    WHEN event_kind='ProviderUsageRecorded' THEN CASE
        WHEN json_type(json_remove(payload_json,'$.invocation_id'),'$.invocation_id') IS NOT NULL THEN ''
        ELSE nullif(substr(json_extract(payload_json,'$.invocation_id'),1,513),'')
    END
    WHEN json_type(json_remove(payload_json,'$.attempt_id'),'$.attempt_id') IS NOT NULL THEN ''
    ELSE nullif(substr(json_extract(payload_json,'$.attempt_id'),1,513),'')
END"#;

pub(super) async fn index_context_attempts(pool: &sqlx::SqlitePool) -> Result<()> {
    // A long tail of non-model events (or no attempts) needs no table scan.
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_runtime_context_anchor
         ON runtime_events(session_id, sequence_no)
         WHERE event_kind IN ('ModelCallStarted','ContextFinalGuardEvaluated')",
    )
    .execute(pool)
    .await?;
    sqlx::query(&format!(
        "CREATE INDEX IF NOT EXISTS idx_runtime_context_attempt
         ON runtime_events(session_id, {ATTEMPT_KEY}) WHERE {ATTEMPT_KINDS}"
    ))
    .execute(pool)
    .await?;
    Ok(())
}

impl SqliteRuntimeStateStore {
    pub async fn list_team_session_live_events(
        &self,
        owner: &zen_agent_domain::UserId,
        session: &SessionId,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.list_team_session_transcript_page(owner, session, None, limit, true).await
    }

    async fn list_team_session_transcript_page(
        &self,
        owner: &zen_agent_domain::UserId,
        session: &SessionId,
        before_seq: Option<i64>,
        limit: usize,
        include_checklist: bool,
    ) -> Result<Vec<RuntimeEventRecord>> {
        let rows = sqlx::query("SELECT * FROM (SELECT e.* FROM runtime_events e JOIN sessions s ON s.session_id=e.session_id WHERE s.owner_id=?1 AND s.session_kind='user' AND s.governance_stop_required=0 AND EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1 AND u.user_id!='00000000-0000-0000-0000-000000000000') AND (s.project_id IS NULL OR EXISTS (SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)) AND s.session_id=?2 AND (?3 IS NULL OR e.sequence_no<?3) AND (e.event_kind IN ('UserPromptSubmitted','AssistantTurnCompleted','AssistantTurnInterrupted','ToolCallCompleted','ToolCallFailed') OR (?5 AND e.event_kind IN ('ExecutionTodoChanged','subagent.spawn.requested','subagent.spawn.decided','subagent.state_changed'))) ORDER BY e.sequence_no DESC LIMIT ?4) ORDER BY sequence_no ASC")
            .bind(owner.0.to_string()).bind(session.0.to_string()).bind(before_seq).bind(limit.clamp(1,500) as i64).bind(include_checklist).fetch_all(&self.read_pool).await?;
        rows.into_iter().map(map_event_row).collect()
    }
}

#[async_trait]
impl RuntimeEventStorePort for SqliteRuntimeStateStore {
    async fn latest_local_context_attempt(
        &self,
        session: &SessionId,
        workspace: &str,
    ) -> Result<Option<Option<zen_agent_domain::ContextAttemptView>>> {
        use zen_agent_domain::{latest_context_attempt, ContextAttemptEvent, UserId};

        let session = session.0.to_string();
        let mut tx = self.read_pool.begin().await?;
        let through: Option<i64> = sqlx::query_scalar(
            "SELECT coalesce((SELECT max(sequence_no) FROM runtime_events WHERE session_id=?1),0)
             FROM sessions WHERE session_id=?1 AND owner_id=?2 AND workspace_id=?3
             AND project_id IS NULL AND session_kind='user' AND governance_stop_required=0",
        )
        .bind(&session)
        .bind(UserId::local_single_user().0.to_string())
        .bind(workspace)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(through) = through else {
            return Ok(None);
        };

        // Select before parsing. A malformed, blocked or still-starting attempt
        // must supersede any previously completed attempt.
        let anchor: Option<(i64, String, Option<String>)> = sqlx::query_as(
            "SELECT sequence_no,event_kind,
             CASE WHEN length(CAST(payload_json AS BLOB))<=131072 THEN payload_json END
             FROM runtime_events INDEXED BY idx_runtime_context_anchor
             WHERE session_id=?1 AND sequence_no<=?2 AND event_kind IN ('ModelCallStarted','ContextFinalGuardEvaluated')
             ORDER BY sequence_no DESC LIMIT 1",
        )
        .bind(&session)
        .bind(through)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((seq, kind, Some(payload))) = anchor else {
            return Ok(Some(None));
        };
        if kind == "ModelCallStarted" {
            return Ok(Some(None));
        }
        let parsed = serde_json::from_str::<serde_json::Value>(&payload).ok();
        let key = parsed
            .as_ref()
            .and_then(|p| p["attempt_id"].as_str())
            .filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.contains('\0'));

        // Retain a duplicate usage so the domain can discard provider tokens
        // while preserving verified source counts. A fourth row makes this a
        // truncated search. Never prefilter on task or route.
        let candidates: Vec<(i64, String, Option<String>)> = if let Some(key) = key {
            sqlx::query_as(&format!(
                "SELECT sequence_no,event_kind,
                 CASE WHEN length(CAST(payload_json AS BLOB))<=131072 AND ({ATTEMPT_KEY})<>''
                      THEN payload_json END
                 FROM runtime_events INDEXED BY idx_runtime_context_attempt
                 WHERE session_id=?1 AND sequence_no<=?2 AND (sequence_no<>?3 OR ({ATTEMPT_KEY})='')
                 AND {ATTEMPT_KINDS} AND ({ATTEMPT_KEY}) IN (?4,'') LIMIT 4"
            ))
            .bind(&session)
            .bind(through)
            .bind(seq)
            .bind(key)
            .fetch_all(&mut *tx)
            .await?
        } else {
            Vec::new()
        };
        tx.commit().await?;
        let mut rows = vec![ContextAttemptEvent {
            session_id: &session,
            sequence_no: seq,
            kind: &kind,
            payload_json: &payload,
        }];
        rows.extend(candidates.iter().map(|(n, k, p)| ContextAttemptEvent {
            session_id: &session,
            sequence_no: *n,
            kind: k,
            payload_json: p.as_deref().unwrap_or(""),
        }));
        Ok(Some(latest_context_attempt(
            &session,
            &rows,
            key.is_some() && candidates.len() < 4,
        )))
    }

    async fn list_session_events_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        session: &SessionId,
        after: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        let rows = sqlx::query("SELECT e.* FROM runtime_events e JOIN sessions s ON s.session_id=e.session_id WHERE s.owner_id=?1 AND EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1 AND u.user_id!='00000000-0000-0000-0000-000000000000') AND (s.project_id IS NULL OR EXISTS (SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)) AND s.session_id=?2 AND e.sequence_no>?3 ORDER BY e.sequence_no LIMIT ?4")
            .bind(owner.0.to_string()).bind(session.0.to_string()).bind(after).bind(limit.clamp(1,512) as i64).fetch_all(&self.read_pool).await?;
        rows.into_iter().map(map_event_row).collect()
    }
    async fn list_session_transcript_events_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        session: &SessionId,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.list_session_transcript_events_before_for_owner(owner, session, None, limit)
            .await
    }
    async fn list_session_transcript_events_before_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        session: &SessionId,
        before_seq: Option<i64>,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.list_team_session_transcript_page(owner, session, before_seq, limit, false).await
    }

    async fn get_latest_submitted_skill_turn(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<LatestSubmittedSkillTurn>> {
        // The prompt and high-water mark come from one SQLite read snapshot.
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query("SELECT sequence_no, CASE WHEN json_valid(payload_json) THEN json_type(payload_json,'$.turn_id') END AS turn_type, CASE WHEN json_valid(payload_json) AND length(json_extract(payload_json,'$.turn_id')) BETWEEN 1 AND 128 THEN json_extract(payload_json,'$.turn_id') END AS turn_id FROM runtime_events WHERE session_id=?1 AND event_kind='UserPromptSubmitted' ORDER BY sequence_no DESC LIMIT 1")
            .bind(session_id.0.to_string()).fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(None);
        };
        let turn_type: Option<String> = row.try_get("turn_type")?;
        let turn_id: Option<String> = row.try_get("turn_id")?;
        let turn_id = turn_id
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| anyhow!("latest skill turn binding is unavailable"))?;
        if turn_type.as_deref() != Some("text") {
            anyhow::bail!("latest skill turn binding is invalid");
        }
        let through: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(sequence_no),0) FROM runtime_events WHERE session_id=?1",
        )
        .bind(session_id.0.to_string())
        .fetch_one(&mut *tx)
        .await?;
        let prompt_sequence_no = row.try_get("sequence_no")?;
        tx.commit().await?;
        Ok(Some(LatestSubmittedSkillTurn {
            turn_id,
            prompt_sequence_no,
            through_sequence_no: through,
        }))
    }

    async fn read_skill_turn_evidence(
        &self,
        query: &SkillTurnEvidenceQuery,
    ) -> Result<SkillTurnEvidencePage> {
        if !(1..=4096).contains(&query.limit)
            || query.after_sequence_no < 0
            || query.through_sequence_no < query.after_sequence_no
        {
            anyhow::bail!("invalid skill evidence window");
        }
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query("SELECT event_id,sequence_no,length(CAST(payload_json AS BLOB)) AS payload_bytes FROM runtime_events WHERE session_id=?1 AND sequence_no>?2 AND sequence_no<=?3 AND event_kind IN ('SkillContextAttached','SkillContextSkipped','AssistantTurnCompleted','AssistantTurnFailed','TurnCancelled') ORDER BY sequence_no LIMIT ?4")
            .bind(query.session_id.0.to_string()).bind(query.after_sequence_no).bind(query.through_sequence_no).bind(query.limit as i64).fetch_all(&mut *tx).await?;
        let last_sequence = rows
            .last()
            .map(|row| row.get::<i64, _>("sequence_no"))
            .unwrap_or(query.after_sequence_no);
        let has_more: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runtime_events WHERE session_id=?1 AND sequence_no>?2 AND sequence_no<=?3 AND event_kind IN ('SkillContextAttached','SkillContextSkipped','AssistantTurnCompleted','AssistantTurnFailed','TurnCancelled'))")
            .bind(query.session_id.0.to_string()).bind(last_sequence).bind(query.through_sequence_no).fetch_one(&mut *tx).await?;
        let mut page = SkillTurnEvidencePage {
            events: Vec::new(),
            has_more,
            payload_unavailable: false,
            materialized_bytes: 0,
        };
        for metadata in rows {
            let length = usize::try_from(metadata.try_get::<i64, _>("payload_bytes")?)?;
            if length > 16 * 1024
                || page
                    .materialized_bytes
                    .checked_add(length)
                    .is_none_or(|next| next > 512 * 1024)
            {
                page.payload_unavailable = true;
                continue;
            }
            let row = sqlx::query("SELECT event_id,session_id,sequence_no,event_kind,payload_json,recorded_at FROM runtime_events WHERE session_id=?1 AND event_id=?2")
                .bind(query.session_id.0.to_string()).bind(metadata.try_get::<String,_>("event_id")?).fetch_one(&mut *tx).await?;
            page.materialized_bytes += length;
            let event = map_event_row(row)?;
            if serde_json::from_str::<serde_json::Value>(&event.payload_json).is_err() {
                page.payload_unavailable = true;
            }
            page.events.push(event);
        }
        tx.commit().await?;
        Ok(page)
    }

    async fn summarize_memory_archivist_window(
        &self,
        session_id: &SessionId,
        after: i64,
        through: i64,
    ) -> Result<zen_agent_domain::MemoryArchivistWindowMetrics> {
        let row = sqlx::query("SELECT COALESCE(SUM(length(CAST(payload_json AS BLOB))),0) AS bytes, COALESCE(SUM(event_kind='AssistantTurnCompleted'),0) AS turns, COALESCE(SUM(event_kind='ToolCallCompleted'),0) AS tools FROM runtime_events WHERE session_id=?1 AND sequence_no>?2 AND sequence_no<=?3")
            .bind(session_id.0.to_string()).bind(after).bind(through).fetch_one(&self.pool).await?;
        Ok(zen_agent_domain::MemoryArchivistWindowMetrics {
            payload_utf8_bytes: u64::try_from(row.get::<i64, _>("bytes"))?,
            completed_turns: u32::try_from(row.get::<i64, _>("turns"))?,
            completed_tool_calls: u32::try_from(row.get::<i64, _>("tools"))?,
        })
    }

    async fn list_memory_archivist_events(
        &self,
        session_id: &SessionId,
        after: i64,
        through: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        if !(1..=4096).contains(&limit) {
            anyhow::bail!("invalid archivist event page limit");
        }
        let rows = sqlx::query("SELECT event_id,session_id,sequence_no,event_kind,payload_json,recorded_at FROM runtime_events WHERE session_id=?1 AND sequence_no>?2 AND sequence_no<=?3 ORDER BY sequence_no LIMIT ?4")
            .bind(session_id.0.to_string()).bind(after).bind(through).bind(limit as i64).fetch_all(&self.pool).await?;
        rows.into_iter().map(map_event_row).collect()
    }

    async fn list_memory_archivist_verdicts(
        &self,
        session_id: &SessionId,
        task_ids: &[String],
        through: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        if task_ids.is_empty() {
            return Ok(vec![]);
        }
        if task_ids.len() > 4096 {
            anyhow::bail!("archivist provenance limit exceeded");
        }
        let mut query = QueryBuilder::new("SELECT event_id,session_id,MAX(sequence_no) AS sequence_no,event_kind,payload_json,recorded_at FROM runtime_events WHERE session_id=");
        query.push_bind(session_id.0.to_string()).push(" AND sequence_no<=").push_bind(through)
            .push(" AND event_kind=").push_bind(RuntimeEventKind::PromptGuardVerdictRecorded.as_str())
            .push(" AND CASE WHEN json_valid(payload_json) THEN json_extract(payload_json,'$.task_id') END IN (");
        let mut values = query.separated(",");
        for task_id in task_ids {
            values.push_bind(task_id);
        }
        query.push(") GROUP BY json_extract(payload_json,'$.task_id') ORDER BY sequence_no");
        query
            .build()
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(map_event_row)
            .collect()
    }

    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        // Two writers (a background managed-program handle and its foreground
        // turn) may race the same `MAX(sequence_no) + 1` allocation. The
        // `(session_id, sequence_no)` uniqueness is the arbiter: the loser
        // recomputes. A SQLite busy snapshot from the same race is retried too.
        const MAX_SEQUENCE_RETRIES: u8 = 5;
        let mut attempt = 0u8;
        loop {
            let mut tx = self.pool.begin().await?;
            match append_runtime_event_on(&mut tx, event.clone()).await {
                Ok(event) => {
                    tx.commit().await?;
                    self.notify_runtime_event(super::RuntimeEventNotice::Session(
                        event.session_id.clone(),
                    ));
                    return Ok(event);
                }
                Err(error) if attempt < MAX_SEQUENCE_RETRIES && is_sequence_race(&error) => {
                    attempt += 1;
                    let _ = tx.rollback().await;
                    tokio::time::sleep(std::time::Duration::from_millis(
                        1u64 << attempt.min(6),
                    ))
                    .await;
                }
                Err(error) => return Err(error),
            }
        }
    }

    async fn list_session_events(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT event_id, session_id, sequence_no, event_kind, payload_json, recorded_at
            FROM runtime_events
            WHERE session_id = ?1
            ORDER BY sequence_no ASC
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_all(&self.read_pool)
        .await?;

        rows.into_iter().map(map_event_row).collect()
    }

    async fn summarize_session_events(
        &self,
        session_id: &SessionId,
    ) -> Result<zen_agent_ports::SessionRuntimeEventSummary> {
        let row = sqlx::query(
            r#"
            SELECT
                (SELECT COUNT(*) FROM runtime_events WHERE session_id = ?1) AS event_count,
                sequence_no,
                event_kind,
                recorded_at
            FROM runtime_events
            WHERE session_id = ?1
            ORDER BY sequence_no DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else {
            return Ok(zen_agent_ports::SessionRuntimeEventSummary {
                event_count: 0,
                last_sequence_no: None,
                last_event_kind: None,
                last_recorded_at: None,
            });
        };

        Ok(zen_agent_ports::SessionRuntimeEventSummary {
            event_count: usize::try_from(row.get::<i64, _>("event_count"))?,
            last_sequence_no: Some(row.get("sequence_no")),
            last_event_kind: Some(row.get::<String, _>("event_kind")),
            last_recorded_at: Some(parse_timestamp(row.get::<&str, _>("recorded_at"))?),
        })
    }

    async fn summarize_sessions(
        &self,
        session_ids: &[SessionId],
    ) -> Result<HashMap<SessionId, SessionRuntimeEventSummary>> {
        if session_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut query = QueryBuilder::<Sqlite>::new(
            "WITH summaries AS (\
             SELECT session_id, COUNT(*) AS event_count, MAX(sequence_no) AS last_sequence_no \
             FROM runtime_events WHERE session_id IN (",
        );
        {
            let mut ids = query.separated(", ");
            for session_id in session_ids {
                ids.push_bind(session_id.0.to_string());
            }
        }
        query.push(
            ") GROUP BY session_id) \
             SELECT s.session_id, s.event_count, s.last_sequence_no, e.event_kind, e.recorded_at \
             FROM summaries s JOIN runtime_events e \
             ON e.session_id = s.session_id AND e.sequence_no = s.last_sequence_no \
             ORDER BY s.session_id ASC",
        );

        let rows = query.build().fetch_all(&self.pool).await?;
        let mut summaries = HashMap::with_capacity(rows.len());
        for row in rows {
            let session_id = SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?);
            summaries.insert(
                session_id,
                SessionRuntimeEventSummary {
                    event_count: usize::try_from(row.get::<i64, _>("event_count"))?,
                    last_sequence_no: Some(row.get("last_sequence_no")),
                    last_event_kind: Some(row.get::<String, _>("event_kind")),
                    last_recorded_at: Some(parse_timestamp(row.get::<&str, _>("recorded_at"))?),
                },
            );
        }
        Ok(summaries)
    }

    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        let legacy_unbounded_limit = usize::try_from(i64::MAX).unwrap_or(usize::MAX);
        self.list_session_events_after_bounded(
            session_id,
            after_sequence_no,
            legacy_unbounded_limit,
        )
        .await
    }

    async fn list_session_events_after_bounded(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let limit = i64::try_from(limit)?;
        let rows = sqlx::query(
            r#"
            SELECT event_id, session_id, sequence_no, event_kind, payload_json, recorded_at
            FROM runtime_events
            WHERE session_id = ?1 AND sequence_no > ?2
            ORDER BY sequence_no ASC
            LIMIT ?3
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(after_sequence_no)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_event_row).collect()
    }

    async fn list_session_events_by_kinds(
        &self,
        session_id: &SessionId,
        event_kinds: &[&str],
    ) -> Result<Vec<RuntimeEventRecord>> {
        if event_kinds.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = (1..=event_kinds.len())
            .map(|index| format!("?{}", index + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            r#"
            SELECT event_id, session_id, sequence_no, event_kind, payload_json, recorded_at
            FROM runtime_events
            WHERE session_id = ?1 AND event_kind IN ({placeholders})
            ORDER BY sequence_no ASC
            "#
        );
        let mut query = sqlx::query(&sql).bind(session_id.0.to_string());
        for kind in event_kinds {
            query = query.bind(*kind);
        }
        let rows = query.fetch_all(&self.pool).await?;
        rows.into_iter().map(map_event_row).collect()
    }

    async fn first_session_events_by_kind(
        &self,
        session_ids: &[SessionId],
        event_kind: &str,
    ) -> Result<HashMap<SessionId, RuntimeEventRecord>> {
        if session_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut query = QueryBuilder::<Sqlite>::new(
            "WITH first_match AS (SELECT session_id, MIN(sequence_no) AS sequence_no \
             FROM runtime_events WHERE event_kind = ",
        );
        query.push_bind(event_kind);
        query.push(" AND session_id IN (");
        {
            let mut ids = query.separated(", ");
            for session_id in session_ids {
                ids.push_bind(session_id.0.to_string());
            }
        }
        query.push(
            ") GROUP BY session_id) \
             SELECT e.event_id, e.session_id, e.sequence_no, e.event_kind, e.payload_json, e.recorded_at \
             FROM runtime_events e JOIN first_match f \
             ON f.session_id = e.session_id AND f.sequence_no = e.sequence_no \
             ORDER BY e.session_id ASC",
        );

        let records = query
            .build()
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(map_event_row)
            .collect::<Result<Vec<_>>>()?;
        Ok(records
            .into_iter()
            .map(|event| (event.session_id.clone(), event))
            .collect())
    }

    async fn list_session_event_replay_metadata_page(
        &self,
        session_id: &SessionId,
        after_sequence_no: Option<i64>,
        through_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventReplayMetadata>> {
        if through_sequence_no < 1 {
            return Err(anyhow!("replay target sequence must be positive"));
        }
        if after_sequence_no.is_some_and(|sequence| sequence < 1) {
            return Err(anyhow!("replay cursor sequence must be positive"));
        }
        if limit == 0 || after_sequence_no.is_some_and(|cursor| cursor >= through_sequence_no) {
            return Ok(Vec::new());
        }
        let limit = i64::try_from(limit)?;
        let rows = sqlx::query(
            r#"
            SELECT event_id,
                   sequence_no,
                   event_kind,
                   length(CAST(payload_json AS BLOB)) AS payload_utf8_bytes,
                   recorded_at
            FROM runtime_events
            WHERE session_id = ?1
              AND (?2 IS NULL OR sequence_no > ?2)
              AND sequence_no <= ?3
            ORDER BY sequence_no ASC
            LIMIT ?4
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(after_sequence_no)
        .bind(through_sequence_no)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_replay_metadata_row).collect()
    }

    async fn materialize_session_events_by_ids(
        &self,
        session_id: &SessionId,
        event_ids: &[RuntimeEventId],
    ) -> Result<Vec<RuntimeEventRecord>> {
        if event_ids.is_empty() {
            return Ok(Vec::new());
        }

        let requested_ids = event_ids
            .iter()
            .map(|event_id| event_id.0.to_string())
            .collect::<HashSet<_>>();
        let mut query_builder = QueryBuilder::<Sqlite>::new(
            "SELECT event_id, session_id, sequence_no, event_kind, payload_json, recorded_at \
             FROM runtime_events WHERE session_id = ",
        );
        query_builder.push_bind(session_id.0.to_string());
        query_builder.push(" AND event_id IN (");
        {
            let mut separated = query_builder.separated(", ");
            for event_id in &requested_ids {
                separated.push_bind(event_id);
            }
        }
        query_builder.push(") ORDER BY sequence_no ASC");

        let rows = query_builder.build().fetch_all(&self.pool).await?;
        let records = rows
            .into_iter()
            .map(map_event_row)
            .collect::<Result<Vec<_>>>()?;
        let mut returned_ids = HashSet::with_capacity(records.len());
        for record in &records {
            let event_id = record.event_id.0.to_string();
            if !requested_ids.contains(&event_id) || !returned_ids.insert(event_id) {
                return Err(anyhow!(
                    "replay materialization returned an invalid event id"
                ));
            }
        }
        Ok(records)
    }
}

fn map_event_row(row: sqlx::sqlite::SqliteRow) -> Result<RuntimeEventRecord> {
    Ok(RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::parse_str(row.get::<&str, _>("event_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        sequence_no: row.get("sequence_no"),
        event_kind: parse_event_kind(row.get::<&str, _>("event_kind"))?,
        payload_json: row.get("payload_json"),
        recorded_at: parse_timestamp(row.get::<&str, _>("recorded_at"))?,
    })
}

#[cfg(test)]
mod skill_turn_query_tests {
    use super::*;

    #[tokio::test]
    async fn skill_turn_window_uses_session_sequence_index() -> Result<()> {
        let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
        let rows = sqlx::query("EXPLAIN QUERY PLAN SELECT event_id,sequence_no,length(CAST(payload_json AS BLOB)) FROM runtime_events WHERE session_id=?1 AND sequence_no>?2 AND sequence_no<=?3 AND event_kind IN ('SkillContextAttached','SkillContextSkipped','AssistantTurnCompleted','AssistantTurnFailed','TurnCancelled') ORDER BY sequence_no LIMIT ?4")
            .bind("session").bind(1_i64).bind(10_i64).bind(4096_i64).fetch_all(&store.pool).await?;
        let details = rows
            .iter()
            .map(|row| row.get::<String, _>("detail"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            details.contains("SEARCH runtime_events USING INDEX"),
            "{details}"
        );
        assert!(
            details.contains("session_id=? AND sequence_no>? AND sequence_no<?"),
            "{details}"
        );
        Ok(())
    }
}

fn map_replay_metadata_row(row: sqlx::sqlite::SqliteRow) -> Result<RuntimeEventReplayMetadata> {
    Ok(RuntimeEventReplayMetadata {
        event_id: RuntimeEventId(Uuid::parse_str(row.get::<&str, _>("event_id"))?),
        sequence_no: row.get("sequence_no"),
        event_kind: parse_event_kind(row.get::<&str, _>("event_kind"))?,
        payload_utf8_bytes: usize::try_from(row.get::<i64, _>("payload_utf8_bytes"))?,
        recorded_at: parse_timestamp(row.get::<&str, _>("recorded_at"))?,
    })
}

fn parse_event_kind(value: &str) -> Result<RuntimeEventKind> {
    match value {
        "SessionStarted" => Ok(RuntimeEventKind::SessionStarted),
        "UserPromptSubmitted" => Ok(RuntimeEventKind::UserPromptSubmitted),
        "ChannelPromptEvidenceRecorded" => Ok(RuntimeEventKind::ChannelPromptEvidenceRecorded),
        "DraftFollowUpResumeCreated" => Ok(RuntimeEventKind::DraftFollowUpResumeCreated),
        "DraftFollowUpResumeBlocked" => Ok(RuntimeEventKind::DraftFollowUpResumeBlocked),
        "DraftFollowUpResumeApprovalEscalated" => {
            Ok(RuntimeEventKind::DraftFollowUpResumeApprovalEscalated)
        }
        "PromptGuardVerdictRecorded" => Ok(RuntimeEventKind::PromptGuardVerdictRecorded),
        "ModelCallStarted" => Ok(RuntimeEventKind::ModelCallStarted),
        "ModelCallCompleted" => Ok(RuntimeEventKind::ModelCallCompleted),
        "subagent.spawn.requested" => Ok(RuntimeEventKind::SubagentSpawnRequested),
        "subagent.spawn.decided" => Ok(RuntimeEventKind::SubagentSpawnDecided),
        "subagent.state_changed" => Ok(RuntimeEventKind::SubagentStateChanged),
        "AssistantDelta" => Ok(RuntimeEventKind::AssistantDelta),
        "AssistantThinkingDelta" => Ok(RuntimeEventKind::AssistantThinkingDelta),
        "ProviderUsageRecorded" => Ok(RuntimeEventKind::ProviderUsageRecorded),
        "ProviderCostEstimated" => Ok(RuntimeEventKind::ProviderCostEstimated),
        "TaskStateChanged" => Ok(RuntimeEventKind::TaskStateChanged),
        "ExecutionTodoChanged" => Ok(RuntimeEventKind::ExecutionTodoChanged),
        "ContextSignalEmitted" => Ok(RuntimeEventKind::ContextSignalEmitted),
        "MemoryRecallShadowCompared" => Ok(RuntimeEventKind::MemoryRecallShadowCompared),
        "ContextFinalGuardEvaluated" => Ok(RuntimeEventKind::ContextFinalGuardEvaluated),
        "AssistantTurnCompleted" => Ok(RuntimeEventKind::AssistantTurnCompleted),
        "TurnCancelled" => Ok(RuntimeEventKind::TurnCancelled),
        "SessionInterrupted" => Ok(RuntimeEventKind::SessionInterrupted),
        "SessionResumed" => Ok(RuntimeEventKind::SessionResumed),
        "GatewayIngressReceived" => Ok(RuntimeEventKind::GatewayIngressReceived),
        "SkillContextAttached" => Ok(RuntimeEventKind::SkillContextAttached),
        "SkillContextSkipped" => Ok(RuntimeEventKind::SkillContextSkipped),
        "SkillRecommendationViewed" => Ok(RuntimeEventKind::SkillRecommendationViewed),
        "SkillPreviewed" => Ok(RuntimeEventKind::SkillPreviewed),
        "SkillAttachmentProposed" => Ok(RuntimeEventKind::SkillAttachmentProposed),
        "SkillAttachmentConfirmed" => Ok(RuntimeEventKind::SkillAttachmentConfirmed),
        "SkillAttachmentRejected" => Ok(RuntimeEventKind::SkillAttachmentRejected),
        "SkillAttachmentProposalExpired" => Ok(RuntimeEventKind::SkillAttachmentProposalExpired),
        "SkillAttachmentProposalStale" => Ok(RuntimeEventKind::SkillAttachmentProposalStale),
        "SessionSkillAttached" => Ok(RuntimeEventKind::SessionSkillAttached),
        "SessionSkillDetached" => Ok(RuntimeEventKind::SessionSkillDetached),
        "SkillPromptIndexMeasured" => Ok(RuntimeEventKind::SkillPromptIndexMeasured),
        "SessionSkillStateRestored" => Ok(RuntimeEventKind::SessionSkillStateRestored),
        "PolicyDecisionRecorded" => Ok(RuntimeEventKind::PolicyDecisionRecorded),
        "SandboxProfileSelected" => Ok(RuntimeEventKind::SandboxProfileSelected),
        "ToolCallRequested" => Ok(RuntimeEventKind::ToolCallRequested),
        "ToolCallStarted" => Ok(RuntimeEventKind::ToolCallStarted),
        "ToolCallFailed" => Ok(RuntimeEventKind::ToolCallFailed),
        "ToolCallCompleted" => Ok(RuntimeEventKind::ToolCallCompleted),
        "BudgetCharged" => Ok(RuntimeEventKind::BudgetCharged),
        "ApprovalRequired" => Ok(RuntimeEventKind::ApprovalRequired),
        "ApprovalResolved" => Ok(RuntimeEventKind::ApprovalResolved),
        "ApprovalRememberedDecisionApplied" => {
            Ok(RuntimeEventKind::ApprovalRememberedDecisionApplied)
        }
        "ApprovalRememberedDecisionRejected" => {
            Ok(RuntimeEventKind::ApprovalRememberedDecisionRejected)
        }
        "BackgroundJobScheduled" => Ok(RuntimeEventKind::BackgroundJobScheduled),
        "BackgroundJobStarted" => Ok(RuntimeEventKind::BackgroundJobStarted),
        "BackgroundJobCompleted" => Ok(RuntimeEventKind::BackgroundJobCompleted),
        "ProviderErrorClassified" => Ok(RuntimeEventKind::ProviderErrorClassified),
        "ReactiveRetryAttemptRecorded" => Ok(RuntimeEventKind::ReactiveRetryAttemptRecorded),
        "KnowledgeRetrievalCompleted" => Ok(RuntimeEventKind::KnowledgeRetrievalCompleted),
        "WebResearchGrantChanged" => Ok(RuntimeEventKind::WebResearchGrantChanged),
        "ModelRetryScheduled" => Ok(RuntimeEventKind::ModelRetryScheduled),
        "ProviderClientRebuilt" => Ok(RuntimeEventKind::ProviderClientRebuilt),
        "ModelFallbackSelected" => Ok(RuntimeEventKind::ModelFallbackSelected),
        "AssistantTurnInterrupted" => Ok(RuntimeEventKind::AssistantTurnInterrupted),
        "AssistantTurnFailed" => Ok(RuntimeEventKind::AssistantTurnFailed),
        "program.run.started" => Ok(RuntimeEventKind::ProgramRunStarted),
        "program.run.finished" => Ok(RuntimeEventKind::ProgramRunFinished),
        "program.run.progress" => Ok(RuntimeEventKind::ProgramRunProgress),
        "program.run.unknown" => Ok(RuntimeEventKind::ProgramRunUnknown),
        "program.reconcile.required" => Ok(RuntimeEventKind::ProgramReconcileRequired),
        "program.run.recovered" => Ok(RuntimeEventKind::ProgramRunRecovered),
        "program.wakeup.suppressed" => Ok(RuntimeEventKind::ProgramWakeupSuppressed),
        "shell.run.started" => Ok(RuntimeEventKind::ShellRunStarted),
        "shell.run.progress" => Ok(RuntimeEventKind::ShellRunProgress),
        "shell.run.finished" => Ok(RuntimeEventKind::ShellRunFinished),
        "skill.reference.read" => Ok(RuntimeEventKind::SkillReferenceRead),
        "approval.trust.auto_approved" => Ok(RuntimeEventKind::ApprovalTrustAutoApproved),
        _ => Err(anyhow!("unknown event_kind: {value}")),
    }
}

/// Reports whether an append lost the `(session_id, sequence_no)` allocation
/// race and may be retried after recomputing the sequence.
fn is_sequence_race(error: &anyhow::Error) -> bool {
    let Some(sqlx::Error::Database(database)) = error.downcast_ref::<sqlx::Error>() else {
        return false;
    };
    if database.is_unique_violation() {
        return true;
    }
    let message = database.message().to_ascii_lowercase();
    message.contains("database is locked")
        || message.contains("database table is locked")
        || message.contains("busy")
}

/// Allocate the next sequence inside the caller's transaction.
pub(super) async fn append_runtime_event_on(    connection: &mut sqlx::SqliteConnection,
    mut event: RuntimeEventRecord,
) -> Result<RuntimeEventRecord> {
    let max_sequence: Option<i64> = sqlx::query_scalar(
        r#"
        SELECT MAX(sequence_no)
        FROM runtime_events
        WHERE session_id = ?1
        "#,
    )
    .bind(event.session_id.0.to_string())
    .fetch_one(&mut *connection)
    .await?;
    event.sequence_no = max_sequence.unwrap_or(0).saturating_add(1);

    sqlx::query(
        r#"
        INSERT INTO runtime_events (
            event_id,
            session_id,
            sequence_no,
            event_kind,
            payload_json,
            recorded_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        "#,
    )
    .bind(event.event_id.0.to_string())
    .bind(event.session_id.0.to_string())
    .bind(event.sequence_no)
    .bind(event.event_kind.as_str())
    .bind(event.payload_json.clone())
    .bind(super::session_store::format_timestamp(event.recorded_at)?)
    .execute(&mut *connection)
    .await?;
    Ok(event)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sqlite_runtime_event_store_roundtrips_shell_run_events() -> Result<()> {
        use zen_agent_domain::{
            ProgramOutputStream, SessionLifecycleState, SessionRecord, ShellRunFinishedPayload,
            ShellRunProgressPayload, ShellRunStartedPayload, UserId,
        };
        use zen_agent_ports::SessionStorePort;

        let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
        let now = time::OffsetDateTime::now_utc();
        let session_id = SessionId(Uuid::new_v4());
        store
            .create_session(SessionRecord {
                owner_id: UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: session_id.clone(),
                workspace_id: "workspace-1".to_owned(),
                authorization_root: std::env::temp_dir(),
                working_directory: std::env::temp_dir(),
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;

        let started = ShellRunStartedPayload {
            execution_id: "exec-1".to_owned(),
            handle_id: Some("sh_exec-1".to_owned()),
            command_preview: "echo hello".to_owned(),
            cwd_relative: ".".to_owned(),
            classification: "read".to_owned(),
            timeout_secs: 120,
            promoted_async: false,
        };
        let progress = ShellRunProgressPayload {
            execution_id: "exec-1".to_owned(),
            handle_id: Some("sh_exec-1".to_owned()),
            stream: ProgramOutputStream::Stderr,
            elapsed_ms: 42,
            line: "building".to_owned(),
        };
        let finished = ShellRunFinishedPayload {
            execution_id: "exec-1".to_owned(),
            handle_id: Some("sh_exec-1".to_owned()),
            status: "completed".to_owned(),
            exit_code: Some(0),
            elapsed_ms: 1_500,
            artifact_id: None,
            stdout_bytes: 2_048,
            stderr_bytes: 64,
            truncated: false,
            wakeup_disposition: "inline".to_owned(),
        };
        let shell_events = [
            (
                RuntimeEventKind::ShellRunStarted,
                serde_json::to_string(&started)?,
            ),
            (
                RuntimeEventKind::ShellRunProgress,
                serde_json::to_string(&progress)?,
            ),
            (
                RuntimeEventKind::ShellRunFinished,
                serde_json::to_string(&finished)?,
            ),
        ];
        for (event_kind, payload_json) in &shell_events {
            store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session_id.clone(),
                    sequence_no: 0,
                    event_kind: event_kind.clone(),
                    payload_json: payload_json.clone(),
                    recorded_at: now,
                })
                .await?;
        }

        let readback = store
            .list_session_events_after_bounded(&session_id, 0, 32)
            .await?
            .into_iter()
            .filter(|event| {
                matches!(
                    event.event_kind,
                    RuntimeEventKind::ShellRunStarted
                        | RuntimeEventKind::ShellRunProgress
                        | RuntimeEventKind::ShellRunFinished
                )
            })
            .collect::<Vec<_>>();

        assert_eq!(readback.len(), 3);
        assert_eq!(readback[0].event_kind, RuntimeEventKind::ShellRunStarted);
        assert_eq!(readback[1].event_kind, RuntimeEventKind::ShellRunProgress);
        assert_eq!(readback[2].event_kind, RuntimeEventKind::ShellRunFinished);
        for (event, (event_kind, payload_json)) in readback.iter().zip(shell_events.iter()) {
            assert_eq!(&event.event_kind, event_kind);
            assert_eq!(&event.payload_json, payload_json);
        }
        Ok(())
    }

    /// A duplicate `(session_id, sequence_no)` insert must be recognized as the
    /// retryable allocation race, so the concurrent-append retry actually fires.
    #[tokio::test]
    async fn unique_sequence_violation_is_recognized_as_a_retryable_race() -> Result<()> {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await?;
        sqlx::query(
            "CREATE TABLE sequence_probe (\
                 session_id TEXT NOT NULL, \
                 sequence_no INTEGER NOT NULL, \
                 UNIQUE(session_id, sequence_no)\
             )",
        )
        .execute(&pool)
        .await?;
        sqlx::query("INSERT INTO sequence_probe VALUES ('session-1', 1)")
            .execute(&pool)
            .await?;
        let conflict = sqlx::query("INSERT INTO sequence_probe VALUES ('session-1', 1)")
            .execute(&pool)
            .await
            .expect_err("a duplicate sequence must be rejected by the UNIQUE constraint");
        let conflict = anyhow::Error::new(conflict);
        assert!(
            is_sequence_race(&conflict),
            "a UNIQUE(session_id, sequence_no) violation must be retried: {conflict:#}"
        );
        pool.close().await;
        Ok(())
    }
}
