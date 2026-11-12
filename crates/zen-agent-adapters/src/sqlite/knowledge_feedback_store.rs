use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use sqlx::{Row, Sqlite, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::*;
use zen_agent_ports::KnowledgeFeedbackStorePort;

fn hash(value: serde_json::Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
fn owner_key(owner: &RetrievalOwner) -> serde_json::Value {
    serde_json::json!([
        owner.workspace_id,
        owner.session_id.0.to_string(),
        owner.task_id,
        owner.turn_id,
        owner.authorization_digest
    ])
}
pub(super) fn safe_error(error: anyhow::Error) -> anyhow::Error {
    let code = error.to_string();
    if code.contains("knowledge.feedback_capacity_exceeded") {
        return anyhow::anyhow!("knowledge.feedback_capacity_exceeded");
    }
    if code.starts_with("knowledge.feedback_")
        && code.len() <= 96
        && code
            .bytes()
            .all(|c| c.is_ascii_lowercase() || b"._".contains(&c))
    {
        return anyhow::anyhow!(code);
    }
    anyhow::anyhow!("knowledge.feedback_store_unavailable")
}
async fn write_lock(tx: &mut Transaction<'_, Sqlite>) -> Result<()> {
    sqlx::query("UPDATE knowledge_feedback_retention SET row_count=row_count WHERE scope=''")
        .execute(&mut **tx)
        .await?;
    Ok(())
}
async fn retention(tx: &mut Transaction<'_, Sqlite>) -> Result<i64> {
    Ok(
        sqlx::query_scalar(
            "SELECT retention_days FROM knowledge_feedback_retention WHERE scope=''",
        )
        .fetch_one(&mut **tx)
        .await?,
    )
}
async fn search_owner(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &RetrievalOwner,
    search: &str,
    now: i64,
) -> Result<sqlx::sqlite::SqliteRow> {
    let row=sqlx::query("SELECT * FROM knowledge_search_runs WHERE search_id=? AND workspace_id=? AND session_id=? AND task_id=? AND turn_id=? AND authorization_digest=? AND expires_at>? AND recorded_at>?-(SELECT retention_days*86400 FROM knowledge_feedback_retention WHERE scope='')")
        .bind(search).bind(&owner.workspace_id).bind(owner.session_id.0.to_string()).bind(&owner.task_id)
        .bind(&owner.turn_id).bind(&owner.authorization_digest).bind(now).bind(now).fetch_optional(&mut **tx).await?
        .ok_or_else(||anyhow::anyhow!("knowledge.feedback_search_unavailable"))?;
    Ok(row)
}
async fn binding(
    tx: &mut Transaction<'_, Sqlite>,
    search: &str,
    source: &str,
    version: &str,
    now: i64,
) -> Result<()> {
    let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM knowledge_source_bindings WHERE search_id=? AND source_id=? AND content_version=? AND expires_at>? AND recorded_at>?-(SELECT retention_days*86400 FROM knowledge_feedback_retention WHERE scope=''))")
        .bind(search).bind(source).bind(version).bind(now).bind(now).fetch_one(&mut **tx).await?;
    ensure!(valid, "knowledge.feedback_source_unavailable");
    Ok(())
}

#[async_trait::async_trait]
impl KnowledgeFeedbackStorePort for SqliteRuntimeStateStore {
    async fn retained_search_owner(
        &self,
        session: &SessionId,
        search: &str,
    ) -> Result<RetrievalOwner> {
        validate_knowledge_feedback_id(search)?;
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let row=sqlx::query("SELECT workspace_id,task_id,turn_id,authorization_digest FROM knowledge_search_runs WHERE search_id=? AND session_id=? AND expires_at>? AND recorded_at>?-(SELECT retention_days*86400 FROM knowledge_feedback_retention WHERE scope='')")
            .bind(search).bind(session.0.to_string()).bind(now).bind(now).fetch_optional(&self.pool).await
            .map_err(|e|safe_error(e.into()))?.ok_or_else(||anyhow::anyhow!("knowledge.feedback_search_unavailable"))?;
        let owner = RetrievalOwner {
            user_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            workspace_id: row.get("workspace_id"),
            session_id: session.clone(),
            task_id: row.get("task_id"),
            turn_id: row.get("turn_id"),
            authorization_digest: row.get("authorization_digest"),
        };
        validate_knowledge_feedback_owner(&owner)?;
        Ok(owner)
    }
    async fn record_use(&self, event: &KnowledgeUseEvent) -> Result<()> {
        event.validate()?;
        let result = self.feedback_record_use(event).await.map_err(safe_error);
        if result.is_err() {
            let _ = self.note_dropped(&event.workspace_id).await;
        }
        result
    }
    async fn record_feedback(
        &self,
        scope: &RetrievalOwner,
        origin: KnowledgeFeedbackOrigin,
        input: &KnowledgeFeedbackInput,
    ) -> Result<KnowledgeFeedbackReceipt> {
        validate_knowledge_feedback_owner(scope)?;
        input.validate()?;
        self.feedback_record_explicit(scope, origin, input)
            .await
            .map_err(safe_error)
    }
    async fn usage(&self, query: &KnowledgeUsageQuery) -> Result<KnowledgeUsageReport> {
        query.validate()?;
        super::knowledge_feedback_usage::usage(&self.pool, query)
            .await
            .map_err(safe_error)
    }
    async fn prune(&self, now: OffsetDateTime, limit: u16) -> Result<u32> {
        ensure!(
            (1..=KNOWLEDGE_FEEDBACK_PRUNE_BATCH).contains(&limit),
            "knowledge.feedback_invalid_prune_limit"
        );
        let result = async {
            let mut tx = self.pool.begin().await?;
            write_lock(&mut tx).await?;
            let n = prune_tx(&mut tx, now.unix_timestamp(), limit).await?;
            tx.commit().await?;
            Ok(n)
        }
        .await;
        result.map_err(safe_error)
    }
    async fn set_retention_days(&self, days: u8) -> Result<()> {
        ensure!((1..=30).contains(&days), "knowledge.feedback_invalid_days");
        sqlx::query("UPDATE knowledge_feedback_retention SET retention_days=? WHERE scope=''")
            .bind(i64::from(days))
            .execute(&self.pool)
            .await
            .map_err(|e| safe_error(e.into()))?;
        Ok(())
    }
    async fn note_dropped(&self, workspace: &str) -> Result<()> {
        validate_knowledge_feedback_workspace(workspace)?;
        // Existing workspace counters need no new row when diagnostics are full.
        let result=async {
            let mut tx=self.pool.begin().await?;write_lock(&mut tx).await?;
            let mut scoped:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM knowledge_feedback_retention WHERE scope=?)").bind(workspace).fetch_one(&mut *tx).await?;
            if !scoped {
                let count:i64=sqlx::query_scalar("SELECT row_count FROM knowledge_feedback_retention WHERE scope=''").fetch_one(&mut *tx).await?;
                if count<(KNOWLEDGE_FEEDBACK_MAX_ROWS as i64) {ensure_counter(&mut tx,workspace).await?;scoped=true;}
            }
            sqlx::query("UPDATE knowledge_feedback_retention SET dropped_count=MIN(dropped_count+1,9223372036854775807) WHERE scope=''").execute(&mut *tx).await?;
            if scoped {sqlx::query("UPDATE knowledge_feedback_retention SET dropped_count=MIN(dropped_count+1,9223372036854775807) WHERE scope=?").bind(workspace).execute(&mut *tx).await?;}
            tx.commit().await?;
            ensure!(scoped,"knowledge.feedback_drop_counter_unavailable");
            Ok(())
        }.await;
        result.map_err(safe_error)
    }
}

async fn ensure_counter(tx: &mut Transaction<'_, Sqlite>, workspace: &str) -> Result<()> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM knowledge_feedback_retention WHERE scope=?)",
    )
    .bind(workspace)
    .fetch_one(&mut **tx)
    .await?;
    if !exists {
        sqlx::query("INSERT INTO knowledge_feedback_retention(scope) VALUES(?)")
            .bind(workspace)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}
impl SqliteRuntimeStateStore {
    async fn feedback_make_room(&self) -> Result<()> {
        let rows: i64 =
            sqlx::query_scalar("SELECT row_count FROM knowledge_feedback_retention WHERE scope=''")
                .fetch_one(&self.pool)
                .await?;
        if rows + 3 > KNOWLEDGE_FEEDBACK_MAX_ROWS as i64 {
            // Commit bounded reclamation even when the subsequent write cannot
            // fit. Live feedback is never evicted to admit diagnostics.
            self.prune(OffsetDateTime::now_utc(), KNOWLEDGE_FEEDBACK_PRUNE_BATCH)
                .await?;
        }
        Ok(())
    }
    async fn feedback_record_use(&self, e: &KnowledgeUseEvent) -> Result<()> {
        self.feedback_make_room().await?;
        let owner = e.owner()?;
        let kind = match e.kind {
            KnowledgeUseKind::SearchCompleted => "SearchCompleted",
            KnowledgeUseKind::FetchSucceeded => "FetchSucceeded",
            KnowledgeUseKind::FetchFailed => "FetchFailed",
            KnowledgeUseKind::ConsumedByModel => "ConsumedByModel",
            KnowledgeUseKind::CitedInFinal => "CitedInFinal",
        };
        let operation = match e.kind {
            KnowledgeUseKind::ConsumedByModel => e.model_request_id.as_deref().unwrap(),
            KnowledgeUseKind::CitedInFinal => e.completion_event_id.as_deref().unwrap(),
            _ => &e.tool_call_id,
        };
        let key = hash(serde_json::json!([
            owner_key(&owner),
            e.search_id,
            e.source_id,
            e.content_version,
            kind,
            operation
        ]));
        let fingerprint = hash(serde_json::json!([
            key,
            e.policy_revision,
            e.result_count,
            e.reason_code
        ]));
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let mut tx = self.pool.begin().await?;
        write_lock(&mut tx).await?;
        let existing=sqlx::query("SELECT dedup_key,fingerprint FROM knowledge_use_events WHERE dedup_key=? OR event_id=? LIMIT 2").bind(&key).bind(&e.event_id).fetch_all(&mut *tx).await?;
        if !existing.is_empty() {
            for row in existing {
                ensure!(
                    row.try_get::<String, _>("dedup_key")? == key
                        && row.try_get::<String, _>("fingerprint")? == fingerprint,
                    "knowledge.feedback_event_conflict"
                );
            }
            tx.commit().await?;
            return Ok(());
        }
        let expires = e.recorded_at.unix_timestamp() + retention(&mut tx).await? * 86400;
        ensure!(expires > now, "knowledge.feedback_expired");
        if e.kind == KnowledgeUseKind::SearchCompleted {
            ensure_counter(&mut tx, &e.workspace_id).await?;
            let existing:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM knowledge_search_runs WHERE search_id=? OR (workspace_id=? AND session_id=? AND task_id=? AND turn_id=? AND tool_call_id=?))")
                .bind(&e.search_id).bind(&e.workspace_id).bind(&e.session_id).bind(&e.task_id).bind(&e.turn_id).bind(&e.tool_call_id).fetch_one(&mut *tx).await?;
            ensure!(!existing, "knowledge.feedback_event_conflict");
            sqlx::query("INSERT INTO knowledge_search_runs(search_id,workspace_id,session_id,task_id,turn_id,authorization_digest,policy_revision,tool_call_id,result_count,reason_code,failed,recorded_at,expires_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)")
                .bind(&e.search_id).bind(&e.workspace_id).bind(&e.session_id).bind(&e.task_id).bind(&e.turn_id).bind(&e.authorization_digest)
                .bind(&e.policy_revision).bind(&e.tool_call_id).bind(i64::from(e.result_count.unwrap())).bind(&e.reason_code)
                .bind(knowledge_search_failed(e.reason_code.as_deref())).bind(e.recorded_at.unix_timestamp()).bind(expires).execute(&mut *tx).await?;
        } else {
            let search = search_owner(&mut tx, &owner, &e.search_id, now).await?;
            ensure!(
                search.try_get::<String, _>("policy_revision")? == e.policy_revision,
                "knowledge.feedback_policy_changed"
            );
            if e.kind != KnowledgeUseKind::FetchFailed {
                ensure!(
                    search.try_get::<i64, _>("result_count")? > 0
                        && search.try_get::<i64, _>("failed")? == 0,
                    "knowledge.feedback_source_unavailable"
                );
                let source = e.source_id.as_deref().unwrap();
                let version = e.content_version.as_deref().unwrap_or("");
                if e.kind == KnowledgeUseKind::FetchSucceeded {
                    let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM knowledge_source_bindings WHERE search_id=? AND source_id=? AND content_version=?)").bind(&e.search_id).bind(source).bind(version).fetch_one(&mut *tx).await?;
                    if !exists {
                        sqlx::query("INSERT INTO knowledge_source_bindings(search_id,source_id,content_version,recorded_at,expires_at) VALUES(?,?,?,?,?)")
                        .bind(&e.search_id).bind(source).bind(version).bind(e.recorded_at.unix_timestamp()).bind(expires).execute(&mut *tx).await?;
                    }
                } else {
                    binding(&mut tx, &e.search_id, source, version, now).await?;
                    if e.kind == KnowledgeUseKind::CitedInFinal {
                        let consumed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM knowledge_use_events WHERE search_id=? AND source_id=? AND content_version=? AND kind='ConsumedByModel' AND model_request_id=? AND expires_at>?)")
                            .bind(&e.search_id).bind(source).bind(version).bind(&e.model_request_id).bind(now).fetch_one(&mut *tx).await?;
                        ensure!(consumed, "knowledge.feedback_not_consumed");
                    }
                }
            }
        }
        sqlx::query("INSERT INTO knowledge_use_events(event_id,dedup_key,fingerprint,search_id,source_id,content_version,kind,tool_call_id,model_request_id,completion_event_id,result_count,reason_code,recorded_at,expires_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(&e.event_id).bind(key).bind(fingerprint).bind(&e.search_id).bind(&e.source_id)
            .bind(e.source_id.as_ref().map(|_|e.content_version.as_deref().unwrap_or(""))).bind(kind).bind(&e.tool_call_id)
            .bind(&e.model_request_id).bind(&e.completion_event_id).bind(e.result_count.map(i64::from)).bind(&e.reason_code).bind(e.recorded_at.unix_timestamp()).bind(expires).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
    async fn feedback_record_explicit(
        &self,
        owner: &RetrievalOwner,
        origin: KnowledgeFeedbackOrigin,
        input: &KnowledgeFeedbackInput,
    ) -> Result<KnowledgeFeedbackReceipt> {
        self.feedback_make_room().await?;
        let key = hash(serde_json::json!([owner_key(owner), input.request_id]));
        let fingerprint = hash(serde_json::json!([origin, input]));
        let mut tx = self.pool.begin().await?;
        write_lock(&mut tx).await?;
        if let Some(row) = sqlx::query(
            "SELECT feedback_id,fingerprint FROM knowledge_feedback WHERE idempotency_key=?",
        )
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?
        {
            ensure!(
                row.try_get::<String, _>("fingerprint")? == fingerprint,
                "knowledge.feedback_request_conflict"
            );
            let receipt = KnowledgeFeedbackReceipt {
                feedback_id: row.try_get("feedback_id")?,
                stored: true,
            };
            tx.commit().await?;
            return Ok(receipt);
        }
        let now = OffsetDateTime::now_utc().unix_timestamp();
        search_owner(&mut tx, owner, &input.search_id, now).await?;
        if let Some(source) = &input.source_id {
            binding(
                &mut tx,
                &input.search_id,
                source,
                input.content_version.as_deref().unwrap_or(""),
                now,
            )
            .await?;
        }
        let receipt = KnowledgeFeedbackReceipt {
            feedback_id: Uuid::new_v4().to_string(),
            stored: true,
        };
        let origin = match origin {
            KnowledgeFeedbackOrigin::AgentObservation => "AgentObservation",
            KnowledgeFeedbackOrigin::UserFeedback => "UserFeedback",
        };
        let label = match input.label {
            KnowledgeFeedbackLabel::Useful => "useful",
            KnowledgeFeedbackLabel::NotUseful => "not-useful",
            KnowledgeFeedbackLabel::Incorrect => "incorrect",
            KnowledgeFeedbackLabel::Outdated => "outdated",
        };
        let expires = now + retention(&mut tx).await? * 86400;
        sqlx::query("INSERT INTO knowledge_feedback(feedback_id,idempotency_key,fingerprint,search_id,request_id,source_id,content_version,origin,label,recorded_at,expires_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)")
            .bind(&receipt.feedback_id).bind(key).bind(fingerprint).bind(&input.search_id).bind(&input.request_id).bind(&input.source_id)
            .bind(input.source_id.as_ref().map(|_|input.content_version.as_deref().unwrap_or(""))).bind(origin).bind(label).bind(now).bind(expires).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(receipt)
    }
}

async fn prune_tx(tx: &mut Transaction<'_, Sqlite>, now: i64, limit: u16) -> Result<u32> {
    let mut left = u64::from(limit);
    let cutoff = now - retention(tx).await? * 86400;
    // No cascade: the entire transaction removes at most limit rows.
    for (table,predicate) in [
        ("knowledge_feedback",""),("knowledge_use_events",""),
        ("knowledge_source_bindings","AND NOT EXISTS(SELECT 1 FROM knowledge_use_events u WHERE u.search_id=knowledge_source_bindings.search_id AND u.source_id=knowledge_source_bindings.source_id AND u.content_version=knowledge_source_bindings.content_version) AND NOT EXISTS(SELECT 1 FROM knowledge_feedback f WHERE f.search_id=knowledge_source_bindings.search_id AND f.source_id=knowledge_source_bindings.source_id AND f.content_version=knowledge_source_bindings.content_version)"),
        ("knowledge_search_runs","AND NOT EXISTS(SELECT 1 FROM knowledge_use_events u WHERE u.search_id=knowledge_search_runs.search_id) AND NOT EXISTS(SELECT 1 FROM knowledge_feedback f WHERE f.search_id=knowledge_search_runs.search_id) AND NOT EXISTS(SELECT 1 FROM knowledge_source_bindings b WHERE b.search_id=knowledge_search_runs.search_id)"),
    ] {
        if left==0 {break;}
        let sql=format!("DELETE FROM {table} WHERE rowid IN (SELECT rowid FROM {table} WHERE (expires_at<=? OR recorded_at<=?) {predicate} ORDER BY expires_at,rowid LIMIT ?)");
        left-=sqlx::query(&sql).bind(now).bind(cutoff).bind(left as i64).execute(&mut **tx).await?.rows_affected();
    }
    Ok((u64::from(limit) - left) as u32)
}
