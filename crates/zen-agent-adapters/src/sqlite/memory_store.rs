use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::{Connection, QueryBuilder, Row};
use std::{collections::HashSet, time::Duration};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    MemoryDepositionCandidate, MemoryDepositionCandidateId, MemoryDepositionDegradedReason,
    MemoryDepositionKind, MemoryDepositionRunId, MemoryDepositionRunSummary,
    MemoryDepositionSkipReason, MemoryDepositionSource, MemoryDepositionState, MemoryEvidenceChunk,
    MemoryEvidenceChunkId, MemoryEvidenceIngestBatch, MemoryEvidenceIngestReceipt,
    MemoryEvidenceLifecycleState, MemoryEvidenceProvenance, MemoryEvidenceQuery,
    MemoryEvidenceReviewState, MemoryEvidenceSourceKind, MemoryEvidenceSourceLink,
    MemoryFtsBackfillStatus, MemoryId, MemoryIdentity, MemoryImportanceRecord,
    MemoryImportanceReviewState, MemoryImportanceSignal, MemoryImportanceSource,
    MemoryImportanceTag, MemoryRecallAdapterPath, MemoryRecallDegradedReason,
    MemoryRecallDiagnostics, MemoryRecallOutcome, MemoryRecallQuery, MemoryRecallReason,
    MemoryRecallResult, MemoryRecallScoreBreakdown, MemoryRecallZeroMatchBucket, MemoryRecord,
    MemoryScope, MemoryVectorCandidate, MemoryVectorIndexScope, MemoryVectorIndexState,
    RecallChannel, RecallChannelBatch, RecallChannelDegradedReason, RecallChannelHit,
    RecallChannelRequest, RecallChannelScore, SessionId, TaskId, RAW_RECALL_IDENTITY_LIMIT_MAX,
};
use zen_agent_ports::{
    AcceptedMemoryImportance, CommittedMemoryImportance, MemoryDepositionStateCounts,
    MemoryDepositionStorePort, MemoryEvidenceStorePort, MemoryFtsMaintenancePort,
    MemoryQualityRecallEvent, MemoryStorePort, MemoryVectorIndexPort,
};

use super::memory_fts_v2::{self, FtsReadinessCache};
use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

const RAW_KEYWORD_SCAN_LIMIT: usize = 512;
const RAW_VECTOR_SCAN_LIMIT: usize = 512;
const RAW_RECALL_PAYLOAD_BYTE_LIMIT: usize = 256 * 1024;
const RAW_RECALL_IO_TIMEOUT: Duration = Duration::from_secs(2);

#[async_trait]
impl MemoryStorePort for SqliteRuntimeStateStore {
    async fn create_memory_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        memory: MemoryRecord,
    ) -> Result<MemoryRecord> {
        memory.validate()?;
        anyhow::ensure!(
            *owner != zen_agent_domain::UserId::local_single_user(),
            "team.retrieval.denied"
        );
        let mut tx = self.pool.begin().await?;
        let enabled: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM team_users WHERE user_id=? AND enabled=1)",
        )
        .bind(owner.0.to_string())
        .fetch_one(&mut *tx)
        .await?;
        anyhow::ensure!(enabled, "team.retrieval.denied");
        insert_memory_tx_for_owner(&mut tx, &memory, owner, &self.fts_readiness).await?;
        tx.commit().await?;
        Ok(memory)
    }
    async fn get_memory_for_owner(
        &self,
        query: &MemoryRecallQuery,
        id: &MemoryId,
    ) -> Result<Option<MemoryRecord>> {
        let records = self
            .resolve_recall_records(query, &[MemoryIdentity(id.clone())])
            .await?;
        Ok(records.into_iter().next())
    }
    async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        memory.validate()?;

        // Owner resolution reads before the insert. Keep both on a writable snapshot.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        insert_memory_tx(&mut tx, &memory, &self.fts_readiness).await?;
        tx.commit().await?;

        Ok(memory)
    }

    async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        memory.validate()?;

        let mut tx = self.pool.begin().await?;
        let updated = sqlx::query(
            r#"
            UPDATE memories
            SET workspace_id = ?2,
                scope = ?3,
                session_id = ?4,
                source_task_id = ?5,
                title = ?6,
                content = ?7,
                updated_at = ?8,
                authority_level = ?9,
                external_scope = ?10
            WHERE memory_id = ?1 AND owner_id='00000000-0000-0000-0000-000000000000'
            "#,
        )
        .bind(memory.memory_id.0.to_string())
        .bind(memory.workspace_id.clone())
        .bind(memory.scope.as_str())
        .bind(memory.session_id.as_ref().map(|id| id.0.to_string()))
        .bind(memory.source_task_id.as_ref().map(|id| id.0.to_string()))
        .bind(memory.title.clone())
        .bind(memory.content.clone())
        .bind(format_timestamp(memory.updated_at)?)
        .bind(memory.authority_level.as_str())
        .bind(memory.external_scope.clone())
        .execute(&mut *tx)
        .await?;

        anyhow::ensure!(updated.rows_affected() == 1, "memory.not_found");
        sqlx::query("DELETE FROM memory_vector_index WHERE memory_id = ?1")
            .bind(memory.memory_id.0.to_string())
            .execute(&mut *tx)
            .await?;
        sync_memory_fts_row(&mut tx, &memory, &self.fts_readiness).await?;
        tx.commit().await?;

        Ok(memory)
    }

    async fn delete_memory(&self, memory_id: &MemoryId) -> Result<bool> {
        const LOCAL_OWNER_ID: &str = "00000000-0000-0000-0000-000000000000";
        let mut tx = self.pool.begin().await?;
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM memories WHERE memory_id = ?1 AND owner_id = ?2")
                .bind(memory_id.0.to_string())
                .bind(LOCAL_OWNER_ID)
                .fetch_optional(&mut *tx)
                .await?;
        if exists.is_none() {
            tx.rollback().await?;
            return Ok(false);
        }
        sqlx::query("DELETE FROM memory_vector_index WHERE memory_id = ?1")
            .bind(memory_id.0.to_string())
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM memory_importance_records WHERE memory_id = ?1")
            .bind(memory_id.0.to_string())
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE memory_deposition_candidates SET accepted_memory_id = NULL WHERE accepted_memory_id = ?1",
        )
        .bind(memory_id.0.to_string())
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM memories WHERE memory_id = ?1 AND owner_id = ?2")
            .bind(memory_id.0.to_string())
            .bind(LOCAL_OWNER_ID)
            .execute(&mut *tx)
            .await?;
        let fts_exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'memory_fts_v2'",
        )
        .fetch_one(&mut *tx)
        .await?;
        if fts_exists > 0 {
            sqlx::query("DELETE FROM memory_fts_v2 WHERE memory_id = ?1")
                .bind(memory_id.0.to_string())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    async fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>> {
        let row = sqlx::query(
            r#"
            SELECT memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at, authority_level, external_scope
            FROM memories
            WHERE memory_id = ?1 AND owner_id='00000000-0000-0000-0000-000000000000'
            "#,
        )
        .bind(memory_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_memory_row).transpose()
    }

    async fn get_memories_by_ids(&self, memory_ids: &[MemoryId]) -> Result<Vec<MemoryRecord>> {
        self.get_memories_by_ids_for_owner(
            &zen_agent_domain::UserId::local_single_user(),
            memory_ids,
        )
        .await
    }

    async fn get_memories_by_ids_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<MemoryRecord>> {
        let mut seen = HashSet::new();
        let mut unique_ids = Vec::with_capacity(memory_ids.len());
        for id in memory_ids {
            if seen.insert(id.clone()) {
                unique_ids.push(id.clone());
            }
        }
        if unique_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::new(
            "SELECT memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at, authority_level, external_scope FROM memories WHERE owner_id=",
        );
        builder.push_bind(owner.0.to_string());
        builder.push(" AND memory_id IN (");
        {
            let mut separated = builder.separated(", ");
            for id in &unique_ids {
                separated.push_bind(id.0.to_string());
            }
        }
        builder.push(")");

        let rows = builder.build().fetch_all(&self.read_pool).await?;
        let mut by_id = std::collections::HashMap::with_capacity(rows.len());
        for row in rows {
            let record = map_memory_row(row)?;
            by_id.insert(record.memory_id.clone(), record);
        }

        let mut ordered = Vec::with_capacity(by_id.len());
        for id in unique_ids {
            if let Some(record) = by_id.remove(&id) {
                ordered.push(record);
            }
        }
        Ok(ordered)
    }

    async fn load_fts_recall_channel(
        &self,
        request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        request.validate()?;
        let terms = tokenize_recall_prompt(&request.query.prompt);
        if terms.is_empty() {
            return Ok(empty_recall_channel_batch(RecallChannel::Fts));
        }
        if !self.fts_recall_enabled {
            let mut batch = empty_recall_channel_batch(RecallChannel::Fts);
            batch.degraded_reason = Some(RecallChannelDegradedReason::FtsDisabled);
            return Ok(batch);
        }
        // Readiness and FTS query run inside one read transaction so both observe
        // the exact same WAL snapshot and share one timeout budget.
        let rows = tokio::time::timeout(RAW_RECALL_IO_TIMEOUT, async {
            let mut tx = self.pool.begin().await?;
            if !self.resolve_fts_ready_in_tx(&mut tx).await.unwrap_or(false) {
                tx.commit().await?;
                return Ok::<_, anyhow::Error>(None);
            }
            let rows = sqlx::query(
                "SELECT memories.memory_id, memories.title, memories.content,
                        bm25(memory_fts_v2, 0.0, 4.0, 1.0) AS rank
                 FROM memory_fts_v2 JOIN memories ON memory_fts_v2.memory_id = memories.memory_id
                 WHERE memories.owner_id = ?8 AND memory_fts_v2 MATCH ?1
                   AND ((?4 = 1 AND memories.scope = 'USER')
                     OR (?5 = 1 AND memories.scope = 'WORKSPACE' AND memories.workspace_id = ?2)
                     OR (?6 = 1 AND memories.scope = 'SESSION' AND memories.workspace_id = ?2
                         AND memories.session_id = ?3))
                   AND ((?9 = 1 AND memories.external_scope IS NULL)
                     OR (?9 = 0 AND (memories.external_scope IS NULL OR memories.external_scope = ?10)))
                 ORDER BY rank ASC, memories.memory_id ASC LIMIT ?7",
            )
            .bind(zen_agent_domain::literal_fts_query(&request.query.prompt).unwrap_or_default())
            .bind(&request.query.workspace_id)
            .bind(request.query.session_id.as_ref().map(|id| id.0.to_string()))
            .bind(request.query.scopes.contains(&MemoryScope::User))
            .bind(request.query.scopes.contains(&MemoryScope::Workspace))
            .bind(request.query.scopes.contains(&MemoryScope::Session))
            .bind(request.hit_limit.saturating_add(1) as i64)
            .bind(request.query.owner_id.0.to_string())
            .bind(request.query.external_scope.is_none())
            .bind(request.query.external_scope.as_deref())
            .fetch_all(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(Some(rows))
        })
        .await
        .map_err(|_| anyhow!("raw FTS recall timed out"))??;
        let Some(rows) = rows else {
            let mut batch = empty_recall_channel_batch(RecallChannel::Fts);
            batch.degraded_reason = Some(RecallChannelDegradedReason::FtsIndexNotReady);
            return Ok(batch);
        };
        let scanned_count = saturating_u32(rows.len());
        let mut hits = rows
            .into_iter()
            .filter(|row| {
                zen_agent_domain::matches_literal_constraints(
                    &format!(
                        "{} {}",
                        row.get::<&str, _>("title"),
                        row.get::<&str, _>("content")
                    ),
                    &request.query.prompt,
                )
            })
            .map(|row| {
                let title = zen_agent_domain::normalize_retrieval_text(row.get::<&str, _>("title"));
                let content =
                    zen_agent_domain::normalize_retrieval_text(row.get::<&str, _>("content"));
                Ok(RecallChannelHit {
                    identity: MemoryIdentity(MemoryId(Uuid::parse_str(
                        row.get::<&str, _>("memory_id"),
                    )?)),
                    score: RecallChannelScore {
                        channel: RecallChannel::Fts,
                        native_score_micros: fts_native_score_micros(row.get::<f64, _>("rank"))?,
                        score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
                        matched_terms: terms
                            .iter()
                            .filter(|term| {
                                term.len() <= zen_agent_domain::RAW_RECALL_MATCHED_TERM_BYTE_LIMIT
                                    && (zen_agent_domain::matches_literal_constraints(&title, term)
                                        || zen_agent_domain::matches_literal_constraints(
                                            &content, term,
                                        ))
                            })
                            .take(zen_agent_domain::RAW_RECALL_MATCHED_TERM_LIMIT)
                            .cloned()
                            .collect(),
                        index_revision: None,
                        source_digest: None,
                    },
                })
            })
            .collect::<Result<Vec<_>>>()?;
        hits.sort_by(raw_recall_hit_order);
        let truncated = hits.len() > request.hit_limit;
        hits.truncate(request.hit_limit);
        Ok(RecallChannelBatch {
            channel: RecallChannel::Fts,
            hits,
            scanned_count,
            truncated,
            degraded_reason: truncated
                .then_some(RecallChannelDegradedReason::ProviderNativePrefilter),
        })
    }

    async fn load_keyword_recall_channel(
        &self,
        request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        request.validate()?;
        let terms = tokenize_recall_prompt(&request.query.prompt);
        if terms.is_empty() {
            return Ok(empty_recall_channel_batch(RecallChannel::Keyword));
        }
        let rows = tokio::time::timeout(
            RAW_RECALL_IO_TIMEOUT,
            sqlx::query(
                "SELECT memory_id, title, content FROM memories WHERE owner_id=?7 AND ((?3 = 1 AND scope = 'USER') OR (?4 = 1 AND scope = 'WORKSPACE' AND workspace_id = ?1) OR (?5 = 1 AND scope = 'SESSION' AND workspace_id = ?1 AND session_id = ?2)) AND ((?8 = 1 AND external_scope IS NULL) OR (?8 = 0 AND (external_scope IS NULL OR external_scope = ?9))) ORDER BY memory_id ASC LIMIT ?6",
            )
            .bind(&request.query.workspace_id)
            .bind(request.query.session_id.as_ref().map(|id| id.0.to_string()))
            .bind(request.query.scopes.contains(&MemoryScope::User))
            .bind(request.query.scopes.contains(&MemoryScope::Workspace))
            .bind(request.query.scopes.contains(&MemoryScope::Session))
            .bind(RAW_KEYWORD_SCAN_LIMIT.saturating_add(1) as i64)
            .bind(request.query.owner_id.0.to_string())
            .bind(request.query.external_scope.is_none())
            .bind(request.query.external_scope.as_deref())
            .fetch_all(&self.pool),
        )
        .await
        .map_err(|_| anyhow!("raw keyword recall timed out"))??;

        let provider_prefiltered = rows.len() > RAW_KEYWORD_SCAN_LIMIT;
        let mut payload_bytes = 0usize;
        let mut scanned_count = 0usize;
        let mut payload_limited = false;
        let mut hits = Vec::new();
        for row in rows.into_iter().take(RAW_KEYWORD_SCAN_LIMIT) {
            let title = row.get::<&str, _>("title");
            let content = row.get::<&str, _>("content");
            let next_bytes = title.len().saturating_add(content.len());
            if payload_bytes.saturating_add(next_bytes) > RAW_RECALL_PAYLOAD_BYTE_LIMIT {
                payload_limited = true;
                break;
            }
            payload_bytes = payload_bytes.saturating_add(next_bytes);
            scanned_count = scanned_count.saturating_add(1);
            if let Some((native_score_micros, matched_terms)) =
                keyword_native_score(title, content, &request.query.prompt, &terms)
            {
                hits.push(RecallChannelHit {
                    identity: MemoryIdentity(MemoryId(Uuid::parse_str(
                        row.get::<&str, _>("memory_id"),
                    )?)),
                    score: RecallChannelScore {
                        channel: RecallChannel::Keyword,
                        native_score_micros,
                        score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
                        matched_terms,
                        index_revision: None,
                        source_digest: None,
                    },
                });
            }
        }
        hits.sort_by(raw_recall_hit_order);
        let hit_limited = hits.len() > request.hit_limit;
        hits.truncate(request.hit_limit);
        let truncated = provider_prefiltered || payload_limited || hit_limited;
        let degraded_reason = if payload_limited {
            Some(RecallChannelDegradedReason::PayloadLimitExceeded)
        } else if provider_prefiltered {
            Some(RecallChannelDegradedReason::ProviderNativePrefilter)
        } else {
            None
        };
        Ok(RecallChannelBatch {
            channel: RecallChannel::Keyword,
            hits,
            scanned_count: saturating_u32(scanned_count),
            truncated,
            degraded_reason,
        })
    }

    async fn resolve_recall_records(
        &self,
        query: &MemoryRecallQuery,
        identities: &[MemoryIdentity],
    ) -> Result<Vec<MemoryRecord>> {
        query.validate()?;
        anyhow::ensure!(
            identities.len() <= RAW_RECALL_IDENTITY_LIMIT_MAX,
            "raw recall identity limit exceeded"
        );
        let mut identities = identities.to_vec();
        identities.sort();
        identities.dedup();
        if identities.is_empty() {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::new(
            "SELECT memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at, authority_level, external_scope FROM memories WHERE memory_id IN (",
        );
        {
            let mut separated = builder.separated(", ");
            for identity in &identities {
                separated.push_bind(identity.0 .0.to_string());
            }
        }
        builder
            .push(") AND owner_id=")
            .push_bind(query.owner_id.0.to_string())
            .push(" AND ((");
        builder
            .push_bind(query.scopes.contains(&MemoryScope::User))
            .push(" = 1 AND scope = 'USER') OR (")
            .push_bind(query.scopes.contains(&MemoryScope::Workspace))
            .push(" = 1 AND scope = 'WORKSPACE' AND workspace_id = ")
            .push_bind(&query.workspace_id)
            .push(") OR (")
            .push_bind(query.scopes.contains(&MemoryScope::Session))
            .push(" = 1 AND scope = 'SESSION' AND workspace_id = ")
            .push_bind(&query.workspace_id)
            .push(" AND session_id = ")
            .push_bind(query.session_id.as_ref().map(|id| id.0.to_string()))
            .push(")) AND ((")
            .push_bind(query.external_scope.is_none())
            .push(" = 1 AND external_scope IS NULL) OR (")
            .push_bind(query.external_scope.is_none())
            .push(" = 0 AND (external_scope IS NULL OR external_scope = ")
            .push_bind(query.external_scope.as_deref())
            .push("))) ORDER BY memory_id ASC");
        let rows =
            tokio::time::timeout(RAW_RECALL_IO_TIMEOUT, builder.build().fetch_all(&self.pool))
                .await
                .map_err(|_| anyhow!("authoritative recall resolution timed out"))??;
        let mut records = rows
            .into_iter()
            .map(map_memory_row)
            .collect::<Result<Vec<_>>>()?;
        for record in &records {
            record.validate()?;
            anyhow::ensure!(
                query.scopes.contains(&record.scope)
                    && memory_matches_query_scope(record, query)
                    && zen_agent_domain::external_scope_matches(
                        record.external_scope.as_deref(),
                        query.external_scope.as_deref(),
                    ),
                "authoritative recall record escaped query scope"
            );
        }
        records.sort_by(|left, right| left.memory_id.0.cmp(&right.memory_id.0));
        Ok(records)
    }

    async fn recall_memories_for_context(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<Vec<MemoryRecallResult>> {
        self.recall_memories_with_fallback(query)
            .await
            .map(|(results, _)| results)
    }

    async fn recall_memories_for_context_with_diagnostics(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<MemoryRecallOutcome> {
        query.validate()?;
        let terms = tokenize_recall_prompt(&query.prompt);
        let candidates = self
            .list_memories_for_owner(&query)
            .await?
            .into_iter()
            .filter(|record| query.scopes.contains(&record.scope))
            .filter(|record| memory_matches_query_scope(record, &query))
            .collect::<Vec<_>>();
        let mut scored_query = query.clone();
        scored_query.min_score = Some(0);
        scored_query.limit = usize::MAX;
        let scored_results = self.recall_memories_for_context(scored_query).await?;
        let scored_count = scored_results.len() as u32;
        let mut unbounded_query = query.clone();
        unbounded_query.limit = usize::MAX;
        let (mut results, fallback) = self.recall_memories_with_fallback(unbounded_query).await?;
        let adapter_path = if self.fts_recall_enabled && !terms.is_empty() && fallback.is_none() {
            MemoryRecallAdapterPath::Fts
        } else {
            MemoryRecallAdapterPath::KeywordFallback
        };
        let post_min_score_count = results.len() as u32;
        results.truncate(query.limit);
        Ok(MemoryRecallOutcome {
            diagnostics: MemoryRecallDiagnostics {
                active_channels: Vec::new(),
                execution_status: None,
                adapter_path,
                candidate_count: candidates.len() as u32,
                scored_count,
                post_min_score_count,
                selected_count: 0,
                zero_match_bucket: if !results.is_empty() {
                    None
                } else if terms.is_empty() {
                    Some(MemoryRecallZeroMatchBucket::NoTerms)
                } else if candidates.is_empty() {
                    Some(MemoryRecallZeroMatchBucket::StoreEmpty)
                } else if scored_count > 0 {
                    Some(MemoryRecallZeroMatchBucket::BelowMinScore)
                } else {
                    None
                },
                degraded_reason: fallback,
            },
            results,
        })
    }

    async fn list_memories_for_context(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        self.list_memories_for_context_scoped(workspace_id, session_id, None)
            .await
    }

    async fn list_memories_for_context_scoped(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
        external_scope: Option<&str>,
    ) -> Result<Vec<MemoryRecord>> {
        self.list_context_memories_for_owner(
            &zen_agent_domain::UserId::local_single_user(),
            workspace_id,
            session_id,
            external_scope,
        )
        .await
    }

    async fn list_context_memories_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        workspace_id: &str,
        session_id: Option<&SessionId>,
        external_scope: Option<&str>,
    ) -> Result<Vec<MemoryRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at, authority_level, external_scope
            FROM memories
            WHERE owner_id = ?5 AND (
                scope = 'USER'
                OR (scope = 'WORKSPACE' AND workspace_id = ?1)
                OR (scope = 'SESSION' AND workspace_id = ?1 AND session_id = ?2))
              AND ((?3 = 1 AND external_scope IS NULL)
                OR (?3 = 0 AND (external_scope IS NULL OR external_scope = ?4)))
            ORDER BY
                CASE scope
                    WHEN 'USER' THEN 0
                    WHEN 'WORKSPACE' THEN 1
                    WHEN 'SESSION' THEN 2
                    ELSE 9
                END ASC,
                updated_at DESC,
                memory_id DESC
            "#,
        )
        .bind(workspace_id)
        .bind(session_id.map(|id| id.0.to_string()))
        .bind(external_scope.is_none())
        .bind(external_scope)
        .bind(owner.0.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_memory_row).collect()
    }

    async fn list_user_memories_by_title_prefix(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
        title_prefix: &str,
    ) -> Result<Vec<MemoryRecord>> {
        self.list_user_memories_by_title_prefix_for_owner(
            &zen_agent_domain::UserId::local_single_user(),
            workspace_id,
            session_id,
            title_prefix,
        )
        .await
    }

    async fn list_user_memories_by_title_prefix_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        _workspace_id: &str,
        _session_id: Option<&SessionId>,
        title_prefix: &str,
    ) -> Result<Vec<MemoryRecord>> {
        // BLOB slicing preserves embedded NULs, which SQLite's text LENGTH ignores.
        let rows = sqlx::query(
            r#"
            SELECT memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at, authority_level, external_scope
            FROM memories
            WHERE owner_id = ?2
              AND scope = 'USER'
              AND external_scope IS NULL
              AND (
                  ?1 = ''
                  OR SUBSTR(CAST(title AS BLOB), 1, LENGTH(CAST(?1 AS BLOB))) = CAST(?1 AS BLOB)
              )
            ORDER BY updated_at DESC, created_at DESC, memory_id DESC
            "#,
        )
        .bind(title_prefix)
        .bind(owner.0.to_string())
        .fetch_all(&self.read_pool)
        .await?;

        let mut records = rows
            .into_iter()
            .map(map_memory_row)
            .collect::<Result<Vec<_>>>()?;
        records.sort_by(|left, right| {
            right
                .updated_at
                .cmp(&left.updated_at)
                .then_with(|| right.created_at.cmp(&left.created_at))
                .then_with(|| right.memory_id.0.cmp(&left.memory_id.0))
        });
        Ok(records)
    }

    async fn list_memory_quality_recall_events(
        &self,
        workspace_id: &str,
        since: OffsetDateTime,
        until: OffsetDateTime,
        limit: u32,
    ) -> Result<Vec<MemoryQualityRecallEvent>> {
        let rows = sqlx::query(
            r#"
            SELECT re.event_kind, re.payload_json, re.recorded_at
            FROM runtime_events re
            JOIN sessions s ON s.session_id = re.session_id
            WHERE s.workspace_id = ?1
              AND re.recorded_at >= ?2
              AND re.recorded_at <= ?3
              AND re.event_kind = 'ToolCallCompleted'
            ORDER BY re.recorded_at DESC, re.sequence_no DESC
            LIMIT ?4
            "#,
        )
        .bind(workspace_id)
        .bind(format_timestamp(since)?)
        .bind(format_timestamp(until)?)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;

        let mut events = Vec::new();
        for row in rows {
            if let Some(event) = memory_quality_recall_event_from_tool_payload(
                workspace_id,
                row.get::<&str, _>("event_kind"),
                row.get::<&str, _>("payload_json"),
                parse_timestamp(row.get::<&str, _>("recorded_at"))?,
            ) {
                events.push(event);
            }
        }
        Ok(events)
    }

    async fn count_committed_memories(&self, workspace_id: &str) -> Result<u32> {
        let row = sqlx::query(
            r#"
            SELECT COUNT(*) AS count
            FROM memories
            WHERE scope = 'WORKSPACE'
              AND workspace_id = ?1
            "#,
        )
        .bind(workspace_id)
        .fetch_one(&self.pool)
        .await?;

        Ok(row.get::<i64, _>("count") as u32)
    }

    async fn count_memories_for_recall(&self, query: &MemoryRecallQuery) -> Result<u32> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memories WHERE owner_id=?6 AND ((?3 = 1 AND scope = 'USER') OR (?4 = 1 AND scope = 'WORKSPACE' AND workspace_id = ?1) OR (?5 = 1 AND scope = 'SESSION' AND workspace_id = ?1 AND session_id = ?2)) AND ((?7 = 1 AND external_scope IS NULL) OR (?7 = 0 AND (external_scope IS NULL OR external_scope = ?8)))")
            .bind(&query.workspace_id)
            .bind(query.session_id.as_ref().map(|id| id.0.to_string()))
            .bind(query.scopes.contains(&MemoryScope::User))
            .bind(query.scopes.contains(&MemoryScope::Workspace))
            .bind(query.scopes.contains(&MemoryScope::Session))
            .bind(query.owner_id.0.to_string())
            .bind(query.external_scope.is_none())
            .bind(query.external_scope.as_deref())
            .fetch_one(&self.pool)
            .await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }
}

fn memory_quality_recall_event_from_tool_payload(
    workspace_id: &str,
    _event_kind: &str,
    payload_json: &str,
    recorded_at: OffsetDateTime,
) -> Option<MemoryQualityRecallEvent> {
    let payload = serde_json::from_str::<serde_json::Value>(payload_json).ok()?;
    let tool_name = payload.get("tool_name")?.as_str()?;
    if tool_name != "memory.recall_on_demand" {
        return None;
    }
    let output_json = payload.get("output_json")?.as_str()?;
    let output = serde_json::from_str::<serde_json::Value>(output_json).ok()?;
    Some(MemoryQualityRecallEvent {
        workspace_id: workspace_id.to_owned(),
        event_kind: tool_name.to_owned(),
        recall_state: output.get("state")?.as_str()?.to_owned(),
        adapter_path: output
            .get("adapter_path")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        selected_count: output
            .get("selected_count")
            .and_then(|value| value.as_u64())
            .unwrap_or_default() as u32,
        zero_match_bucket: output
            .get("zero_match_bucket")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        degraded_reason: output
            .get("degraded_reason")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        recorded_at,
    })
}

impl SqliteRuntimeStateStore {
    async fn list_memories_for_owner(
        &self,
        query: &MemoryRecallQuery,
    ) -> Result<Vec<MemoryRecord>> {
        let rows=sqlx::query("SELECT * FROM memories WHERE owner_id=?1 AND ((?4 AND scope='USER') OR (?5 AND scope='WORKSPACE' AND workspace_id=?2) OR (?6 AND scope='SESSION' AND workspace_id=?2 AND session_id=?3)) AND ((?7 = 1 AND external_scope IS NULL) OR (?7 = 0 AND (external_scope IS NULL OR external_scope = ?8))) ORDER BY memory_id").bind(query.owner_id.0.to_string()).bind(&query.workspace_id).bind(query.session_id.as_ref().map(|id|id.0.to_string())).bind(query.scopes.contains(&MemoryScope::User)).bind(query.scopes.contains(&MemoryScope::Workspace)).bind(query.scopes.contains(&MemoryScope::Session)).bind(query.external_scope.is_none()).bind(query.external_scope.as_deref()).fetch_all(&self.pool).await?;
        rows.into_iter().map(map_memory_row).collect()
    }

    async fn recall_memories_with_fallback(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<(Vec<MemoryRecallResult>, Option<MemoryRecallDegradedReason>)> {
        query.validate()?;
        let terms = tokenize_recall_prompt(&query.prompt);
        let min_score = query.min_score.unwrap_or(1);
        let fallback_reason = if self.fts_recall_enabled && !terms.is_empty() {
            match self.recall_fts_memories(&query, &terms, min_score).await {
                Ok(Some(results)) => return Ok((results, None)),
                Ok(None) => Some(MemoryRecallDegradedReason::FtsUnavailable),
                Err(_) => Some(MemoryRecallDegradedReason::KeywordFallback),
            }
        } else {
            None
        };
        let records = self.list_memories_for_owner(&query).await?;

        let mut results = records
            .into_iter()
            .filter(|record| query.scopes.contains(&record.scope))
            .filter(|record| {
                zen_agent_domain::external_scope_matches(
                    record.external_scope.as_deref(),
                    query.external_scope.as_deref(),
                )
            })
            .filter_map(|record| score_memory_recall_candidate(record, &query, &terms, min_score))
            .collect::<Vec<_>>();

        if let Some(reason) = fallback_reason {
            for result in &mut results {
                result.degraded_reason = Some(reason);
            }
        }

        results.sort_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| {
                    memory_scope_rank(&right.record.scope)
                        .cmp(&memory_scope_rank(&left.record.scope))
                })
                .then_with(|| right.record.updated_at.cmp(&left.record.updated_at))
                .then_with(|| left.record.memory_id.0.cmp(&right.record.memory_id.0))
        });
        results.truncate(query.limit);

        Ok((results, fallback_reason))
    }

    async fn get_memory_importance_record(
        &self,
        workspace_id: &str,
        memory_id: &MemoryId,
    ) -> Result<Option<MemoryImportanceRecord>> {
        let row = sqlx::query(
            r#"
            SELECT workspace_id, memory_id, tag, signal, source, review_state, operator_note, created_at, updated_at
            FROM memory_importance_records
            WHERE workspace_id = ?1
              AND memory_id = ?2
            "#,
        )
        .bind(workspace_id)
        .bind(memory_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_memory_importance_record_row).transpose()
    }

    async fn recall_fts_memories(
        &self,
        query: &MemoryRecallQuery,
        terms: &[String],
        min_score: u32,
    ) -> Result<Option<Vec<MemoryRecallResult>>> {
        let mut tx = self.pool.begin().await?;
        if !self.resolve_fts_ready_in_tx(&mut tx).await? {
            tx.commit().await?;
            return Ok(None);
        }
        let rows = sqlx::query(
            "SELECT memories.memory_id, memories.workspace_id, memories.scope, memories.session_id,
                    memories.source_task_id, memories.title, memories.content, memories.created_at,
                    memories.updated_at, memories.authority_level, memories.external_scope,
                    bm25(memory_fts_v2, 0.0, 4.0, 1.0) AS rank
             FROM memory_fts_v2 JOIN memories ON memory_fts_v2.memory_id = memories.memory_id
             WHERE memories.owner_id = ?4 AND memory_fts_v2 MATCH ?1
               AND (memories.scope = 'USER'
                 OR (memories.scope = 'WORKSPACE' AND memories.workspace_id = ?2)
                 OR (memories.scope = 'SESSION' AND memories.workspace_id = ?2
                     AND memories.session_id = ?3))
               AND ((?5 = 1 AND memories.external_scope IS NULL)
                 OR (?5 = 0 AND (memories.external_scope IS NULL OR memories.external_scope = ?6)))",
        )
        .bind(zen_agent_domain::literal_fts_query(&query.prompt).unwrap_or_default())
        .bind(&query.workspace_id)
        .bind(query.session_id.as_ref().map(|id| id.0.to_string()))
        .bind(query.owner_id.0.to_string())
        .bind(query.external_scope.is_none())
        .bind(query.external_scope.as_deref())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let mut results = rows
            .into_iter()
            .filter_map(|row| {
                let rank = row.get::<f64, _>("rank");
                let record = map_memory_row(row).ok()?;
                (query.scopes.contains(&record.scope)
                    && memory_matches_query_scope(&record, query)
                    && zen_agent_domain::external_scope_matches(
                        record.external_scope.as_deref(),
                        query.external_scope.as_deref(),
                    )
                    && zen_agent_domain::matches_literal_constraints(
                        &format!("{} {}", record.title, record.content),
                        &query.prompt,
                    ))
                .then(|| score_fts_memory_recall_candidate(record, min_score, rank, terms))?
            })
            .collect::<Vec<_>>();
        let existing_ids = results
            .iter()
            .map(|result| result.record.memory_id.clone())
            .collect::<HashSet<_>>();
        let continuity = self.list_memories_for_owner(&query).await?;
        results.extend(
            continuity
                .into_iter()
                .filter(|record| {
                    matches!(record.scope, MemoryScope::Session)
                        && query.scopes.contains(&MemoryScope::Session)
                        && !existing_ids.contains(&record.memory_id)
                })
                .filter_map(|record| {
                    score_fts_memory_recall_candidate(record, min_score, 0.0, &[])
                }),
        );
        results.sort_by(recall_result_order);
        results.truncate(query.limit);
        Ok(Some(results))
    }
}

#[async_trait]
impl MemoryVectorIndexPort for SqliteRuntimeStateStore {
    async fn inspect_memory_vector_index(
        &self,
        scope: &MemoryVectorIndexScope,
    ) -> Result<MemoryVectorIndexState> {
        let parts = scope.partitions()?;
        if parts.is_empty() {
            return Ok(MemoryVectorIndexState::Unavailable);
        }
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query("SELECT m.*, v.source_digest, v.scope AS vector_scope, v.workspace_id AS vector_workspace FROM memories m LEFT JOIN memory_vector_index v ON m.memory_id = v.memory_id WHERE m.owner_id=?1 AND ((?2 AND m.scope = 'USER') OR (?3 AND m.scope = 'WORKSPACE' AND m.workspace_id = ?4))")
            .bind(scope.owner_id.0.to_string()).bind(scope.scopes.contains(&MemoryScope::User))
            .bind(scope.scopes.contains(&MemoryScope::Workspace)).bind(&scope.workspace_id).fetch_all(&mut *tx).await?;
        let metadata = sqlx::query("SELECT partition_key FROM memory_vector_index_metadata WHERE partition_key = ?1 OR partition_key = ?2")
            .bind(&parts[0].key).bind(parts.get(1).map(|p| &p.key)).fetch_all(&mut *tx).await?;
        let old_count = sqlx::query("SELECT COUNT(*) AS count FROM memory_vector_index v JOIN memories m ON v.memory_id=m.memory_id WHERE m.owner_id=?1 AND ((?2 AND v.scope='USER') OR (?3 AND v.scope='WORKSPACE' AND v.workspace_id=?4))")
            .bind(scope.owner_id.0.to_string()).bind(scope.scopes.contains(&MemoryScope::User))
            .bind(scope.scopes.contains(&MemoryScope::Workspace)).bind(&scope.workspace_id).fetch_one(&mut *tx).await?.get::<i64, _>("count");
        let mut complete = true;
        for row in &rows {
            let record = map_memory_row_ref(&row)?;
            complete &= row.get::<Option<String>, _>("source_digest").as_deref()
                == Some(zen_agent_domain::memory_vector_source_digest(&record).as_str());
            complete &= row.get::<Option<String>, _>("vector_scope").as_deref()
                == Some(record.scope.as_str());
            complete &= row.get::<Option<String>, _>("vector_workspace") == record.workspace_id;
        }
        tx.commit().await?;
        Ok(if metadata.is_empty() && old_count == 0 {
            MemoryVectorIndexState::Empty
        } else if metadata.len() != parts.len() || !complete {
            MemoryVectorIndexState::Stale
        } else {
            MemoryVectorIndexState::Ready
        })
    }

    async fn rebuild_committed_memory_vectors(
        &self,
        scope: &MemoryVectorIndexScope,
    ) -> Result<u32> {
        let parts = scope.partitions()?;
        anyhow::ensure!(!parts.is_empty(), "memory.vector_scope.unsupported");
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("DELETE FROM memory_vector_index WHERE memory_id IN (SELECT memory_id FROM memories WHERE owner_id=?1) AND ((?2 AND scope = 'USER') OR (?3 AND scope = 'WORKSPACE' AND workspace_id = ?4))")
            .bind(scope.owner_id.0.to_string()).bind(scope.scopes.contains(&MemoryScope::User))
            .bind(scope.scopes.contains(&MemoryScope::Workspace)).bind(&scope.workspace_id)
            .execute(&mut *tx)
            .await?;
        let rows = sqlx::query(
            "SELECT memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at, authority_level, external_scope FROM memories WHERE owner_id=?1 AND ((?2 AND scope = 'USER') OR (?3 AND scope = 'WORKSPACE' AND workspace_id = ?4)) ORDER BY memory_id ASC",
        )
        .bind(scope.owner_id.0.to_string()).bind(scope.scopes.contains(&MemoryScope::User))
        .bind(scope.scopes.contains(&MemoryScope::Workspace)).bind(&scope.workspace_id)
        .fetch_all(&mut *tx)
        .await?;
        let records = rows
            .into_iter()
            .map(map_memory_row)
            .collect::<Result<Vec<_>>>()?;
        let mut revisions = std::collections::HashMap::new();
        for part in parts {
            let partition = part.key;
            let row = sqlx::query("INSERT INTO memory_vector_index_metadata(partition_key, rebuild_revision, updated_at) VALUES (?1, 1, ?2) ON CONFLICT(partition_key) DO UPDATE SET rebuild_revision = rebuild_revision + 1, updated_at = excluded.updated_at RETURNING rebuild_revision")
                .bind(&partition).bind(format_timestamp(OffsetDateTime::now_utc())?).fetch_one(&mut *tx).await?;
            revisions.insert(partition, row.get::<i64, _>("rebuild_revision"));
        }
        for record in &records {
            let terms =
                tokenize_recall_prompt(&format!("{} {}", record.title, record.content)).join(" ");
            sqlx::query(
                "INSERT OR REPLACE INTO memory_vector_index (memory_id, workspace_id, scope, index_revision, content_terms, updated_at, source_digest) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .bind(record.memory_id.0.to_string())
            .bind(record.workspace_id.clone())
            .bind(record.scope.as_str())
            .bind(revisions[&zen_agent_domain::SemanticPartition::for_owner(&scope.owner_id,
                if record.scope == MemoryScope::User { zen_agent_domain::SemanticPartition::parse("USER")? }
                else { zen_agent_domain::SemanticPartition::workspace(&scope.workspace_id)? })?.key])
            .bind(terms)
            .bind(format_timestamp(OffsetDateTime::now_utc())?)
            .bind(zen_agent_domain::memory_vector_source_digest(record))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(records.len() as u32)
    }

    async fn query_memory_vector_candidates(
        &self,
        query: MemoryRecallQuery,
        context: &zen_agent_domain::MemoryVectorQueryContext,
    ) -> Result<Vec<MemoryVectorCandidate>> {
        query.validate()?;
        let batch = self
            .load_vector_recall_channel(RecallChannelRequest::for_query(query.clone()), context)
            .await?;
        Ok(batch
            .hits
            .into_iter()
            .filter(|hit| {
                hit.score.native_score_micros / 1000 >= i64::from(query.min_score.unwrap_or(1))
            })
            .take(query.limit)
            .map(|hit| MemoryVectorCandidate {
                memory_id: hit.identity.0,
                score: (hit.score.native_score_micros / 1000) as u32,
                index_revision: hit.score.index_revision.unwrap_or_default(),
                source_digest: hit.score.source_digest,
            })
            .collect())
    }

    async fn delete_memory_vector_index(&self, scope: &MemoryVectorIndexScope) -> Result<u32> {
        anyhow::ensure!(
            !scope.partitions()?.is_empty(),
            "memory.vector_scope.unsupported"
        );
        let result = sqlx::query(
            "DELETE FROM memory_vector_index WHERE memory_id IN (SELECT memory_id FROM memories WHERE owner_id=?1) AND ((?2 AND scope = 'USER') OR (?3 AND scope = 'WORKSPACE' AND workspace_id = ?4))",
        )
        .bind(scope.owner_id.0.to_string()).bind(scope.scopes.contains(&MemoryScope::User))
        .bind(scope.scopes.contains(&MemoryScope::Workspace)).bind(&scope.workspace_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() as u32)
    }

    async fn load_vector_recall_channel(
        &self,
        request: RecallChannelRequest,
        _context: &zen_agent_domain::MemoryVectorQueryContext,
    ) -> Result<RecallChannelBatch> {
        request.validate()?;
        let query_terms = tokenize_recall_prompt(&request.query.prompt);
        if query_terms.is_empty() {
            return Ok(empty_recall_channel_batch(RecallChannel::Vector));
        }
        let rows = tokio::time::timeout(
            RAW_RECALL_IO_TIMEOUT,
            sqlx::query(
                "SELECT m.*, v.index_revision, v.content_terms, v.source_digest FROM memory_vector_index v JOIN memories m ON v.memory_id = m.memory_id AND v.scope = m.scope AND v.workspace_id IS m.workspace_id WHERE m.owner_id=?5 AND ((?2 = 1 AND m.scope = 'USER') OR (?3 = 1 AND m.scope = 'WORKSPACE' AND m.workspace_id = ?1)) AND ((?6 = 1 AND m.external_scope IS NULL) OR (?6 = 0 AND (m.external_scope IS NULL OR m.external_scope = ?7))) ORDER BY m.memory_id ASC LIMIT ?4",
            )
            .bind(&request.query.workspace_id)
            .bind(request.query.scopes.contains(&MemoryScope::User))
            .bind(request.query.scopes.contains(&MemoryScope::Workspace))
            .bind(RAW_VECTOR_SCAN_LIMIT.saturating_add(1) as i64)
            .bind(request.query.owner_id.0.to_string())
            .bind(request.query.external_scope.is_none())
            .bind(request.query.external_scope.as_deref())
            .fetch_all(&self.pool),
        )
        .await
        .map_err(|_| anyhow!("raw vector recall timed out"))??;

        let provider_prefiltered = rows.len() > RAW_VECTOR_SCAN_LIMIT;
        let mut payload_bytes = 0usize;
        let mut scanned_count = 0usize;
        let mut payload_limited = false;
        let mut hits = Vec::new();
        for row in rows.into_iter().take(RAW_VECTOR_SCAN_LIMIT) {
            let record = map_memory_row_ref(&row)?;
            if !zen_agent_domain::external_scope_matches(
                record.external_scope.as_deref(),
                request.query.external_scope.as_deref(),
            ) {
                continue;
            }
            let source_digest = row.get::<Option<String>, _>("source_digest");
            if source_digest.as_deref()
                != Some(zen_agent_domain::memory_vector_source_digest(&record).as_str())
            {
                continue;
            }
            let content_terms = row.get::<&str, _>("content_terms");
            if payload_bytes.saturating_add(content_terms.len()) > RAW_RECALL_PAYLOAD_BYTE_LIMIT {
                payload_limited = true;
                break;
            }
            payload_bytes = payload_bytes.saturating_add(content_terms.len());
            scanned_count = scanned_count.saturating_add(1);
            let indexed_terms = content_terms.split_whitespace().collect::<HashSet<_>>();
            let matched_terms = query_terms
                .iter()
                .filter(|term| indexed_terms.contains(term.as_str()))
                .collect::<Vec<_>>();
            if matched_terms.is_empty() {
                continue;
            }
            let overlap = saturating_u32(matched_terms.len());
            let index_revision = u64::try_from(row.get::<i64, _>("index_revision"))?;
            let evidence = matched_terms
                .into_iter()
                .filter(|term| term.len() <= zen_agent_domain::RAW_RECALL_MATCHED_TERM_BYTE_LIMIT)
                .take(zen_agent_domain::RAW_RECALL_MATCHED_TERM_LIMIT)
                .cloned()
                .collect();
            hits.push(RecallChannelHit {
                identity: MemoryIdentity(MemoryId(Uuid::parse_str(
                    row.get::<&str, _>("memory_id"),
                )?)),
                score: RecallChannelScore {
                    channel: RecallChannel::Vector,
                    native_score_micros: i64::from(overlap) * 100_000,
                    score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
                    matched_terms: evidence,
                    index_revision: Some(index_revision),
                    source_digest,
                },
            });
        }
        hits.sort_by(raw_recall_hit_order);
        let hit_limited = hits.len() > request.hit_limit;
        hits.truncate(request.hit_limit);
        let truncated = provider_prefiltered || payload_limited || hit_limited;
        let degraded_reason = if payload_limited {
            Some(RecallChannelDegradedReason::PayloadLimitExceeded)
        } else if provider_prefiltered {
            Some(RecallChannelDegradedReason::ProviderNativePrefilter)
        } else {
            None
        };
        Ok(RecallChannelBatch {
            channel: RecallChannel::Vector,
            hits,
            scanned_count: saturating_u32(scanned_count),
            truncated,
            degraded_reason,
        })
    }
}

#[async_trait]
impl MemoryFtsMaintenancePort for SqliteRuntimeStateStore {
    async fn backfill_memory_fts(&self, limit: usize) -> Result<MemoryFtsBackfillStatus> {
        // Keep the connection checked out until the committed readiness is published.
        let mut connection = self.pool.acquire().await?;
        let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
        let status = memory_fts_v2::backfill(&mut tx, limit).await?;
        let (conn_stamp, data_version) = memory_fts_v2::probe_tx_generation(&mut tx).await?;
        tx.commit().await?;
        self.fts_readiness
            .publish(conn_stamp, data_version, status.ready);
        Ok(status)
    }
}

async fn sync_memory_fts_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    memory: &MemoryRecord,
    fts_readiness: &FtsReadinessCache,
) -> Result<()> {
    memory_fts_v2::sync(
        tx,
        &memory.memory_id.0.to_string(),
        &memory.title,
        &memory.content,
    )
    .await?;
    fts_readiness.invalidate_unready();
    Ok(())
}

fn tokenize_recall_prompt(prompt: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    zen_agent_domain::retrieval_fragments(prompt)
        .into_iter()
        .filter_map(|part| {
            let token = part;
            if token.len() >= 2 && seen.insert(token.clone()) {
                Some(token)
            } else {
                None
            }
        })
        .collect()
}

fn empty_recall_channel_batch(channel: RecallChannel) -> RecallChannelBatch {
    RecallChannelBatch {
        channel,
        hits: Vec::new(),
        scanned_count: 0,
        truncated: false,
        degraded_reason: None,
    }
}

fn saturating_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn fts_native_score_micros(rank: f64) -> Result<i64> {
    anyhow::ensure!(rank.is_finite(), "non-finite FTS rank");
    Ok((-rank * 1_000_000.0)
        .round()
        .clamp(i64::MIN as f64, i64::MAX as f64) as i64)
}

fn keyword_native_score(
    title: &str,
    content: &str,
    prompt: &str,
    terms: &[String],
) -> Option<(i64, Vec<String>)> {
    let title = zen_agent_domain::normalize_retrieval_text(title);
    let content = zen_agent_domain::normalize_retrieval_text(content);
    let prompt = zen_agent_domain::normalize_retrieval_text(prompt.trim());
    let mut title_exact = 0u32;
    let mut title_partial = 0u32;
    let mut content_term = 0u32;
    let mut matched_terms = Vec::new();
    if !prompt.is_empty()
        && title.contains(&prompt)
        && zen_agent_domain::matches_literal_constraints(&title, &prompt)
    {
        title_exact = 60;
    }
    for term in terms {
        let title_match = zen_agent_domain::matches_literal_constraints(&title, term);
        let content_match = zen_agent_domain::matches_literal_constraints(&content, term);
        if title_match {
            title_partial = title_partial.saturating_add(20);
        }
        if content_match {
            content_term = content_term.saturating_add(8);
        }
        if (title_match || content_match)
            && term.len() <= zen_agent_domain::RAW_RECALL_MATCHED_TERM_BYTE_LIMIT
            && matched_terms.len() < zen_agent_domain::RAW_RECALL_MATCHED_TERM_LIMIT
        {
            matched_terms.push(term.clone());
        }
    }
    let native_score = title_exact
        .saturating_add(title_partial)
        .saturating_add(content_term);
    (native_score > 0).then(|| (i64::from(native_score) * 1_000, matched_terms))
}

fn raw_recall_hit_order(left: &RecallChannelHit, right: &RecallChannelHit) -> std::cmp::Ordering {
    right
        .score
        .native_score_micros
        .cmp(&left.score.native_score_micros)
        .then_with(|| left.identity.cmp(&right.identity))
}

fn memory_scope_rank(scope: &MemoryScope) -> i64 {
    match scope {
        MemoryScope::Session => 3,
        MemoryScope::Workspace => 2,
        MemoryScope::User => 1,
    }
}

fn score_memory_recall_candidate(
    record: MemoryRecord,
    query: &MemoryRecallQuery,
    terms: &[String],
    min_score: u32,
) -> Option<MemoryRecallResult> {
    if !memory_matches_query_scope(&record, query) {
        return None;
    }

    let title = zen_agent_domain::normalize_retrieval_text(&record.title);
    let content = zen_agent_domain::normalize_retrieval_text(&record.content);
    let prompt = zen_agent_domain::normalize_retrieval_text(query.prompt.trim());
    let mut score = 0u32;
    let mut title_exact = 0u32;
    let mut title_partial = 0u32;
    let mut content_term = 0u32;
    let mut scope_boost = 0u32;
    let mut reason = MemoryRecallReason::ScopePriority;
    let mut matched_terms = Vec::new();

    if !prompt.is_empty() && title.contains(&prompt) {
        title_exact = 60;
        score = score.saturating_add(title_exact);
        reason = MemoryRecallReason::TitleExact;
    }

    for term in terms {
        let title_match = zen_agent_domain::matches_literal_constraints(&title, term);
        let content_match = zen_agent_domain::matches_literal_constraints(&content, term);
        if title_match {
            title_partial = title_partial.saturating_add(20);
            score = score.saturating_add(20);
            if !matches!(reason, MemoryRecallReason::TitleExact) {
                reason = MemoryRecallReason::TitlePartial;
            }
        }
        if content_match {
            content_term = content_term.saturating_add(8);
            score = score.saturating_add(8);
            if matches!(reason, MemoryRecallReason::ScopePriority) {
                reason = MemoryRecallReason::ContentTermMatch;
            }
        }
        if title_match || content_match {
            matched_terms.push(term.clone());
        }
    }

    match record.scope {
        MemoryScope::Session => {
            scope_boost = 30;
            score = score.saturating_add(scope_boost);
            if matched_terms.is_empty() {
                reason = MemoryRecallReason::ScopePriority;
            }
        }
        MemoryScope::Workspace if !matched_terms.is_empty() => {
            scope_boost = 6;
            score = score.saturating_add(scope_boost);
        }
        MemoryScope::User if !matched_terms.is_empty() => {
            scope_boost = 4;
            score = score.saturating_add(scope_boost);
        }
        _ => {}
    }

    if !matches!(record.scope, MemoryScope::Session) && score < min_score {
        return None;
    }

    Some(MemoryRecallResult {
        record,
        score,
        reason,
        matched_terms,
        degraded_reason: None,
        score_breakdown: Some(MemoryRecallScoreBreakdown {
            scoring_version: 1,
            title_exact,
            title_partial,
            content_term,
            scope_boost,
            importance_boost: 0,
            recency_boost: 0,
            fts_rank_component: None,
            vector_score_component: None,
            normalized_score_component: None,
            adapter_path: MemoryRecallAdapterPath::KeywordFallback,
        }),
    })
}

fn score_fts_memory_recall_candidate(
    record: MemoryRecord,
    min_score: u32,
    rank: f64,
    matched_terms: &[String],
) -> Option<MemoryRecallResult> {
    let relevance = (-rank * 1_000_000.0).max(0.0);
    let fts_rank_component = ((900.0 * relevance / (1.0 + relevance)).round() as u32).clamp(1, 900);
    let scope_boost = match record.scope {
        MemoryScope::Session => 30,
        MemoryScope::Workspace => 6,
        MemoryScope::User => 4,
    };
    let score = fts_rank_component.saturating_add(scope_boost);
    if !matches!(record.scope, MemoryScope::Session) && score < min_score {
        return None;
    }
    let title = zen_agent_domain::normalize_retrieval_text(&record.title);
    let content = zen_agent_domain::normalize_retrieval_text(&record.content);
    let matched_terms = matched_terms
        .iter()
        .filter(|term| {
            zen_agent_domain::matches_literal_constraints(&title, term)
                || zen_agent_domain::matches_literal_constraints(&content, term)
        })
        .cloned()
        .collect();
    Some(MemoryRecallResult {
        record,
        score,
        reason: MemoryRecallReason::ContentTermMatch,
        matched_terms,
        degraded_reason: None,
        score_breakdown: Some(MemoryRecallScoreBreakdown {
            scoring_version: 1,
            title_exact: 0,
            title_partial: 0,
            content_term: 0,
            scope_boost,
            importance_boost: 0,
            recency_boost: 0,
            fts_rank_component: Some(fts_rank_component),
            vector_score_component: None,
            normalized_score_component: None,
            adapter_path: MemoryRecallAdapterPath::Fts,
        }),
    })
}

fn recall_result_order(
    left: &MemoryRecallResult,
    right: &MemoryRecallResult,
) -> std::cmp::Ordering {
    right
        .score
        .cmp(&left.score)
        .then_with(|| {
            memory_scope_rank(&right.record.scope).cmp(&memory_scope_rank(&left.record.scope))
        })
        .then_with(|| right.record.updated_at.cmp(&left.record.updated_at))
        .then_with(|| left.record.memory_id.0.cmp(&right.record.memory_id.0))
}

fn memory_matches_query_scope(record: &MemoryRecord, query: &MemoryRecallQuery) -> bool {
    match record.scope {
        MemoryScope::User => true,
        MemoryScope::Workspace => {
            record.workspace_id.as_deref() == Some(query.workspace_id.as_str())
        }
        MemoryScope::Session => {
            record.workspace_id.as_deref() == Some(query.workspace_id.as_str())
                && query
                    .session_id
                    .as_ref()
                    .is_some_and(|session_id| record.session_id.as_ref() == Some(session_id))
        }
    }
}

#[async_trait]
impl MemoryEvidenceStorePort for SqliteRuntimeStateStore {
    async fn ingest_memory_evidence(
        &self,
        batch: MemoryEvidenceIngestBatch,
    ) -> Result<MemoryEvidenceIngestReceipt> {
        let mut tx = self.pool.begin().await?;
        let mut admitted_count = 0u32;
        let mut dropped_count = 0u32;
        let mut duplicate_count = 0u32;
        let mut chunk_ids = Vec::with_capacity(batch.chunks.len());

        for chunk in &batch.chunks {
            chunk.validate()?;
            chunk_ids.push(chunk.chunk_id.clone());
            let result = sqlx::query(
                r#"
                INSERT OR IGNORE INTO memory_evidence_chunks (
                    chunk_id, workspace_id, normalized_content, content_byte_count, chunk_index, score,
                    lifecycle_state, review_state, source_kind, source_identity, source_session_id,
                    source_task_id, source_goal_id, source_tool_call_id, source_channel_id,
                    source_runtime_event_id, captured_at, normalization_version, drop_reason,
                    created_at, updated_at
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)
                "#,
            )
            .bind(chunk.chunk_id.0.clone())
            .bind(chunk.workspace_id.clone())
            .bind(chunk.normalized_content.clone())
            .bind(chunk.content_byte_count as i64)
            .bind(chunk.chunk_index as i64)
            .bind(i64::from(chunk.score))
            .bind(chunk.lifecycle_state.as_str())
            .bind(chunk.review_state.as_str())
            .bind(chunk.provenance.source_kind.as_str())
            .bind(chunk.provenance.source_identity.clone())
            .bind(chunk.provenance.source_session_id.as_ref().map(|id| id.0.to_string()))
            .bind(chunk.provenance.source_task_id.as_ref().map(|id| id.0.to_string()))
            .bind(chunk.provenance.source_goal_id.clone())
            .bind(chunk.provenance.source_tool_call_id.clone())
            .bind(chunk.provenance.source_channel_id.clone())
            .bind(chunk.provenance.source_runtime_event_id.clone())
            .bind(format_timestamp(chunk.provenance.captured_at)?)
            .bind(chunk.provenance.normalization_version.clone())
            .bind(chunk.drop_reason.clone())
            .bind(format_timestamp(chunk.created_at)?)
            .bind(format_timestamp(chunk.updated_at)?)
            .execute(&mut *tx)
            .await?;

            if result.rows_affected() == 0 {
                duplicate_count += 1;
            } else if matches!(chunk.lifecycle_state, MemoryEvidenceLifecycleState::Dropped) {
                dropped_count += 1;
            } else {
                admitted_count += 1;
            }

            for link in batch
                .source_links
                .iter()
                .filter(|link| link.chunk_id == chunk.chunk_id)
            {
                sqlx::query(
                    r#"
                    INSERT OR IGNORE INTO memory_evidence_source_links (
                        chunk_id, source_kind, source_identity, source_detail_json, created_at
                    )
                    VALUES (?1, ?2, ?3, ?4, ?5)
                    "#,
                )
                .bind(link.chunk_id.0.clone())
                .bind(link.source_kind.as_str())
                .bind(link.source_identity.clone())
                .bind(link.source_detail_json.clone())
                .bind(format_timestamp(link.created_at)?)
                .execute(&mut *tx)
                .await?;
            }
        }

        tx.commit().await?;

        Ok(MemoryEvidenceIngestReceipt {
            admitted_count,
            dropped_count,
            duplicate_count,
            chunk_ids,
            degraded_reason: None,
        })
    }

    async fn get_memory_evidence_chunk(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Option<MemoryEvidenceChunk>> {
        let row = sqlx::query(
            r#"
            SELECT
                chunk_id, workspace_id, normalized_content, content_byte_count, chunk_index, score,
                lifecycle_state, review_state, source_kind, source_identity, source_session_id,
                source_task_id, source_goal_id, source_tool_call_id, source_channel_id,
                source_runtime_event_id, captured_at, normalization_version, drop_reason,
                created_at, updated_at
            FROM memory_evidence_chunks
            WHERE chunk_id = ?1
            "#,
        )
        .bind(chunk_id.0.clone())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_memory_evidence_chunk_row).transpose()
    }

    async fn list_memory_evidence(
        &self,
        query: MemoryEvidenceQuery,
    ) -> Result<Vec<MemoryEvidenceChunk>> {
        let lifecycle_filter = normalize_lifecycle_filters(query.include_lifecycle_states.as_ref());
        let review_filter = normalize_review_filters(query.include_review_states.as_ref());
        let scope_kind = query.scope.as_str();

        let rows = sqlx::query(
            r#"
            SELECT
                chunk_id, workspace_id, normalized_content, content_byte_count, chunk_index, score,
                lifecycle_state, review_state, source_kind, source_identity, source_session_id,
                source_task_id, source_goal_id, source_tool_call_id, source_channel_id,
                source_runtime_event_id, captured_at, normalization_version, drop_reason,
                created_at, updated_at
            FROM memory_evidence_chunks
            WHERE workspace_id = ?1
              AND (
                    (?2 = 'GOAL' AND ?3 IS NOT NULL AND source_goal_id = ?3)
                 OR (?2 = 'SESSION' AND ?4 IS NOT NULL AND source_session_id = ?4)
                 OR (?2 = 'WORKSPACE')
              )
              AND (
                    (?5 = 1 AND lifecycle_state = 'ADMITTED')
                 OR (?6 = 1 AND lifecycle_state = 'DROPPED')
                 OR (?7 = 1 AND lifecycle_state = 'BUFFERED')
                 OR (?8 = 1 AND lifecycle_state = 'SEALED')
              )
              AND (
                    (?9 = 1 AND review_state = 'ACCEPTED')
                 OR (?10 = 1 AND review_state = 'PENDING_REVIEW')
                 OR (?11 = 1 AND review_state = 'REJECTED')
              )
            ORDER BY score DESC, updated_at DESC, chunk_id DESC
            LIMIT ?12
            "#,
        )
        .bind(query.workspace_id)
        .bind(scope_kind)
        .bind(query.goal_id)
        .bind(query.session_id.map(|id| id.0.to_string()))
        .bind(lifecycle_filter.admitted)
        .bind(lifecycle_filter.dropped)
        .bind(lifecycle_filter.buffered)
        .bind(lifecycle_filter.sealed)
        .bind(review_filter.accepted)
        .bind(review_filter.pending_review)
        .bind(review_filter.rejected)
        .bind(i64::from(query.limit))
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(map_memory_evidence_chunk_row)
            .collect()
    }

    async fn list_memory_evidence_source_links(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Vec<MemoryEvidenceSourceLink>> {
        let rows = sqlx::query(
            r#"
            SELECT chunk_id, source_kind, source_identity, source_detail_json, created_at
            FROM memory_evidence_source_links
            WHERE chunk_id = ?1
            ORDER BY created_at ASC, source_identity ASC
            "#,
        )
        .bind(chunk_id.0.clone())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(map_memory_evidence_source_link_row)
            .collect()
    }

    async fn update_memory_evidence_lifecycle(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
        lifecycle: MemoryEvidenceLifecycleState,
        review_state: MemoryEvidenceReviewState,
        reason: Option<String>,
    ) -> Result<Option<MemoryEvidenceChunk>> {
        let now = format_timestamp(time::OffsetDateTime::now_utc())?;
        sqlx::query(
            r#"
            UPDATE memory_evidence_chunks
            SET lifecycle_state = ?2, review_state = ?3, drop_reason = ?4, updated_at = ?5
            WHERE chunk_id = ?1
            "#,
        )
        .bind(chunk_id.0.clone())
        .bind(lifecycle.as_str())
        .bind(review_state.as_str())
        .bind(reason)
        .bind(now)
        .execute(&self.pool)
        .await?;

        self.get_memory_evidence_chunk(chunk_id).await
    }
}

#[async_trait]
impl MemoryDepositionStorePort for SqliteRuntimeStateStore {
    async fn list_pending_memory_archivist_progress(
        &self,
        limit: u32,
    ) -> Result<Vec<zen_agent_domain::MemoryArchivistProgress>> {
        let rows = sqlx::query("SELECT * FROM memory_archivist_progress WHERE pending_through_sequence IS NOT NULL ORDER BY updated_at,workspace_id,session_id LIMIT ?1")
            .bind(i64::from(limit.min(100))).fetch_all(&self.pool).await?;
        rows.into_iter().map(map_archivist_progress).collect()
    }

    async fn get_memory_archivist_progress(
        &self,
        workspace_id: &str,
        session_id: &SessionId,
    ) -> Result<Option<zen_agent_domain::MemoryArchivistProgress>> {
        let row = sqlx::query(
            "SELECT * FROM memory_archivist_progress WHERE workspace_id=?1 AND session_id=?2",
        )
        .bind(workspace_id)
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_archivist_progress).transpose()
    }

    async fn commit_memory_archivist_page(
        &self,
        page: zen_agent_domain::MemoryArchivistPageCommit,
    ) -> Result<zen_agent_domain::MemoryArchivistPageCommitOutcome> {
        use zen_agent_domain::{MemoryArchivistPageCommitOutcome, MemoryArchivistProgress};
        if !(1..=4096).contains(&page.max_source_events)
            || !(1..=128).contains(&page.max_candidates)
            || page.items.len() > page.max_source_events
            || page.run.workspace_id != page.workspace_id
        {
            anyhow::bail!("invalid memory archivist page bounds");
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT * FROM memory_archivist_progress WHERE workspace_id=?1 AND session_id=?2",
        )
        .bind(&page.workspace_id)
        .bind(page.session_id.0.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let previous = row.map(map_archivist_progress).transpose()?;
        if previous.as_ref().map(|progress| progress.revision) != page.expected_revision {
            return Ok(MemoryArchivistPageCommitOutcome::Conflict);
        }
        let workspace: Option<String> =
            sqlx::query_scalar("SELECT workspace_id FROM sessions WHERE session_id=?1")
                .bind(page.session_id.0.to_string())
                .fetch_optional(&mut *tx)
                .await?;
        if workspace.as_deref() != Some(page.workspace_id.as_str()) {
            anyhow::bail!("archivist session workspace mismatch");
        }
        let mut scanned = previous
            .as_ref()
            .map_or(0, |progress| progress.scanned_through_sequence);
        if page.pending_through_sequence < scanned
            || previous
                .as_ref()
                .and_then(|p| p.pending_through_sequence)
                .is_some_and(|through| through != page.pending_through_sequence)
        {
            anyhow::bail!("invalid archivist pending window");
        }
        // Prove the page includes every raw event in order, including irrelevant ones.
        let events = sqlx::query("SELECT event_id,sequence_no FROM runtime_events WHERE session_id=?1 AND sequence_no>?2 AND sequence_no<=?3 ORDER BY sequence_no LIMIT ?4")
            .bind(page.session_id.0.to_string()).bind(scanned).bind(page.pending_through_sequence)
            .bind(page.max_source_events as i64).fetch_all(&mut *tx).await?;
        if events.len() != page.items.len()
            || events
                .iter()
                .zip(&page.items)
                .any(|(event, item)| event.get::<i64, _>("sequence_no") != item.sequence_no)
        {
            anyhow::bail!("archivist page skipped or reordered source events");
        }
        let latest: Option<i64> =
            sqlx::query_scalar("SELECT MAX(sequence_no) FROM runtime_events WHERE session_id=?1")
                .bind(page.session_id.0.to_string())
                .fetch_one(&mut *tx)
                .await?;
        if page.pending_through_sequence > latest.unwrap_or(0) {
            anyhow::bail!("archivist pending window exceeds persisted events");
        }
        let first_source = page.items.first().map_or(scanned, |item| item.sequence_no);
        let mut run = page.run;
        run.session_id = Some(page.session_id.clone());
        run.proposed_count = 0;
        run.skipped_count = 0;
        run.duplicate_count = 0;
        run.degraded_count = 0;
        run.degraded_reason = None;
        let initial = scanned;
        let mut inserted = 0;
        for (item, event) in page.items.into_iter().zip(events) {
            if let Some(input) = item.admission {
                if input.candidate.workspace_id != page.workspace_id
                    || input.candidate.source_sequence_start != Some(item.sequence_no)
                    || input.candidate.source_sequence_end != Some(item.sequence_no)
                    || input.candidate.source_event_ids != vec![event.get::<String, _>("event_id")]
                {
                    anyhow::bail!("archivist candidate provenance does not match page");
                }
                let known: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM memory_deposition_candidates WHERE duplicate_key=?1",
                )
                .bind(&input.candidate.duplicate_key)
                .fetch_one(&mut *tx)
                .await?;
                if known == 0 && inserted == page.max_candidates {
                    break;
                }
                let receipt = admit_deposition_tx(
                    &mut tx,
                    input.candidate,
                    input.accepted_memory,
                    false,
                    &self.fts_readiness,
                )
                .await?;
                if receipt.inserted {
                    inserted += 1;
                    match receipt.candidate.state {
                        MemoryDepositionState::Proposed | MemoryDepositionState::Accepted => {
                            run.proposed_count += 1
                        }
                        MemoryDepositionState::Skipped => run.skipped_count += 1,
                        MemoryDepositionState::Degraded => run.degraded_count += 1,
                        MemoryDepositionState::Rejected => {}
                    }
                } else {
                    run.duplicate_count += 1;
                }
            }
            scanned = item.sequence_no;
        }
        run.source_sequence_start = Some(if scanned > initial {
            first_source
        } else {
            initial
        });
        run.source_sequence_end = Some(scanned);
        let progress = MemoryArchivistProgress {
            workspace_id: page.workspace_id,
            session_id: page.session_id,
            scanned_through_sequence: scanned,
            pending_through_sequence: (scanned < page.pending_through_sequence)
                .then_some(page.pending_through_sequence),
            revision: previous
                .as_ref()
                .map_or(1, |p| p.revision.saturating_add(1)),
            updated_at: run.created_at,
        };
        persist_deposition_run_tx(&mut tx, &run).await?;
        sqlx::query("INSERT INTO memory_archivist_progress(workspace_id,session_id,scanned_through_sequence,pending_through_sequence,revision,updated_at) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(workspace_id,session_id) DO UPDATE SET scanned_through_sequence=excluded.scanned_through_sequence,pending_through_sequence=excluded.pending_through_sequence,revision=excluded.revision,updated_at=excluded.updated_at")
            .bind(&progress.workspace_id).bind(progress.session_id.0.to_string()).bind(progress.scanned_through_sequence)
            .bind(progress.pending_through_sequence).bind(i64::try_from(progress.revision)?).bind(format_timestamp(progress.updated_at)?)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(MemoryArchivistPageCommitOutcome::Committed { progress, run })
    }

    async fn persist_memory_deposition_candidate(
        &self,
        candidate: MemoryDepositionCandidate,
    ) -> Result<MemoryDepositionCandidate> {
        Ok(self
            .persist_deposition_atomic(candidate, None, true)
            .await?
            .candidate)
    }

    async fn admit_memory_deposition(
        &self,
        input: zen_agent_domain::MemoryDepositionAdmission,
    ) -> Result<zen_agent_domain::MemoryDepositionAdmissionReceipt> {
        if input.candidate.state == MemoryDepositionState::Accepted
            && input.accepted_memory.is_none()
        {
            anyhow::bail!("accepted deposition requires an atomic memory write");
        }
        self.persist_deposition_atomic(input.candidate, input.accepted_memory, false)
            .await
    }

    async fn get_memory_deposition_candidate_by_duplicate_key(
        &self,
        duplicate_key: &str,
    ) -> Result<Option<MemoryDepositionCandidate>> {
        let row =
            sqlx::query("SELECT * FROM memory_deposition_candidates WHERE duplicate_key = ?1")
                .bind(duplicate_key)
                .fetch_optional(&self.pool)
                .await?;
        row.map(map_memory_deposition_candidate_row).transpose()
    }
    async fn list_latest_memory_deposition_candidates(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionCandidate>> {
        let rows = sqlx::query(
            r#"
            SELECT
                candidate_id, workspace_id, scope, kind, state, source, rule_sub_key,
                duplicate_key, title_preview, content_preview, confidence_label, importance_signal, reason,
                source_event_ids_json, source_sequence_start, source_sequence_end,
                skip_reason, degraded_reason, accepted_memory_id, created_at, updated_at
            FROM memory_deposition_candidates
            WHERE workspace_id = ?1
            ORDER BY created_at DESC, candidate_id DESC
            LIMIT ?2
            "#,
        )
        .bind(workspace_id)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(map_memory_deposition_candidate_row)
            .collect()
    }

    async fn list_accepted_memory_importance(
        &self,
        workspace_id: &str,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<AcceptedMemoryImportance>> {
        if memory_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::new(
            r#"
            SELECT c.accepted_memory_id, c.scope, c.importance_signal
            FROM memory_deposition_candidates c
            JOIN memories m ON m.memory_id = c.accepted_memory_id AND m.scope = c.scope
            WHERE (m.scope = 'USER' OR (c.workspace_id =
            "#,
        );
        builder.push_bind(workspace_id);
        builder.push(" AND m.workspace_id = ");
        builder.push_bind(workspace_id);
        builder.push(
            r#"
              )) AND c.state = 'accepted'
              AND c.accepted_memory_id IS NOT NULL
              AND c.importance_signal IS NOT NULL
              AND c.accepted_memory_id IN (
            "#,
        );
        let mut separated = builder.separated(", ");
        for memory_id in memory_ids {
            separated.push_bind(memory_id.0.to_string());
        }
        separated.push_unseparated(
            r#")
            ORDER BY c.updated_at DESC, c.candidate_id DESC
            "#,
        );

        let rows = builder.build().fetch_all(&self.pool).await?;
        let mut seen = HashSet::new();
        let mut annotations = Vec::new();
        for row in rows {
            let memory_id = MemoryId(Uuid::parse_str(row.get::<&str, _>("accepted_memory_id"))?);
            if !seen.insert(memory_id.clone()) {
                continue;
            }
            annotations.push(AcceptedMemoryImportance {
                memory_id,
                scope: parse_memory_scope(row.get::<&str, _>("scope"))?,
                importance_signal: parse_memory_importance_signal(
                    row.get::<&str, _>("importance_signal"),
                )?,
            });
        }
        Ok(annotations)
    }

    async fn persist_memory_importance_record(
        &self,
        record: MemoryImportanceRecord,
    ) -> Result<MemoryImportanceRecord> {
        record.validate()?;
        sqlx::query(
            r#"
            INSERT OR REPLACE INTO memory_importance_records (
                workspace_id,
                memory_id,
                tag,
                signal,
                source,
                review_state,
                operator_note,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            "#,
        )
        .bind(record.workspace_id.clone())
        .bind(record.memory_id.0.to_string())
        .bind(record.tag.as_str())
        .bind(record.signal.as_str())
        .bind(record.source.as_str())
        .bind(record.review_state.as_str())
        .bind(record.operator_note.clone())
        .bind(format_timestamp(record.created_at)?)
        .bind(format_timestamp(record.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(record)
    }

    async fn review_memory_importance_tag(
        &self,
        workspace_id: &str,
        memory_id: &MemoryId,
        review_state: MemoryImportanceReviewState,
        operator_note: Option<String>,
        now: OffsetDateTime,
    ) -> Result<Option<MemoryImportanceRecord>> {
        sqlx::query(
            r#"
            UPDATE memory_importance_records
            SET review_state = ?3,
                operator_note = ?4,
                updated_at = ?5
            WHERE workspace_id = ?1
              AND memory_id = ?2
            "#,
        )
        .bind(workspace_id)
        .bind(memory_id.0.to_string())
        .bind(review_state.as_str())
        .bind(operator_note)
        .bind(format_timestamp(now)?)
        .execute(&self.pool)
        .await?;

        self.get_memory_importance_record(workspace_id, memory_id)
            .await
    }

    async fn list_committed_memory_importance_tags(
        &self,
        workspace_id: &str,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<CommittedMemoryImportance>> {
        if memory_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::new(
            r#"
            SELECT mir.memory_id, m.scope, mir.tag, mir.source
            FROM memory_importance_records mir
            JOIN memories m ON m.memory_id = mir.memory_id
            WHERE mir.workspace_id =
            "#,
        );
        builder.push_bind(workspace_id);
        builder.push(
            r#"
              AND mir.review_state IN ('committed', 'overridden')
              AND mir.memory_id IN (
            "#,
        );
        let mut separated = builder.separated(", ");
        for memory_id in memory_ids {
            separated.push_bind(memory_id.0.to_string());
        }
        separated.push_unseparated(
            r#")
            ORDER BY mir.updated_at DESC, mir.memory_id DESC
            "#,
        );

        let rows = builder.build().fetch_all(&self.pool).await?;
        rows.into_iter()
            .map(|row| {
                Ok(CommittedMemoryImportance {
                    memory_id: MemoryId(Uuid::parse_str(row.get::<&str, _>("memory_id"))?),
                    scope: parse_memory_scope(row.get::<&str, _>("scope"))?,
                    tag: parse_memory_importance_tag(row.get::<&str, _>("tag"))?,
                    source: parse_memory_importance_source(row.get::<&str, _>("source"))?,
                })
            })
            .collect()
    }

    async fn list_latest_memory_importance_records(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryImportanceRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT workspace_id,
                   memory_id,
                   tag,
                   signal,
                   source,
                   review_state,
                   operator_note,
                   created_at,
                   updated_at
            FROM memory_importance_records
            WHERE workspace_id = ?1
            ORDER BY updated_at DESC, memory_id DESC
            LIMIT ?2
            "#,
        )
        .bind(workspace_id)
        .bind(limit.clamp(1, 128) as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(map_memory_importance_record_row)
            .collect()
    }

    async fn list_accepted_workspace_tool_rule_memory_ids(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<MemoryId>> {
        let rows = sqlx::query(
            r#"
            SELECT accepted_memory_id
            FROM memory_deposition_candidates
            WHERE workspace_id = ?1
              AND scope = 'WORKSPACE'
              AND kind = 'tool_rule'
              AND state = 'accepted'
              AND accepted_memory_id IS NOT NULL
            ORDER BY updated_at DESC, accepted_memory_id ASC
            LIMIT ?2
            "#,
        )
        .bind(workspace_id)
        .bind(limit.clamp(1, 128) as i64)
        .fetch_all(&self.pool)
        .await?;

        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        for row in rows {
            let memory_id = MemoryId(Uuid::parse_str(row.get::<&str, _>("accepted_memory_id"))?);
            if seen.insert(memory_id.clone()) {
                ids.push(memory_id);
            }
        }
        Ok(ids)
    }

    async fn list_tool_rule_ids_for_prompt(
        &self,
        owner: &zen_agent_domain::UserId,
        workspace_id: &str,
        limit: usize,
        recalled: &[MemoryId],
    ) -> Result<Vec<MemoryId>> {
        // Apply scope and deduplicate before taking the projection page.
        // Include rule matches beyond that page as IDs only, so ordinary
        // memory recall cannot bypass either the count or the text limit.
        let recalled = recalled
            .iter()
            .map(|id| id.0.to_string())
            .collect::<Vec<_>>();
        let ids = sqlx::query_scalar::<_, String>(
            r#"
            WITH scoped AS (
                SELECT m.memory_id, d.updated_at AS ts,
                       CASE WHEN substr(d.updated_at, -1) = 'Z' THEN 'Z'
                            ELSE substr(d.updated_at, -6) END AS zone
                FROM memory_deposition_candidates d
                JOIN memories m ON m.memory_id = d.accepted_memory_id
                WHERE d.workspace_id = ?1 AND m.workspace_id = ?1
                  AND d.scope = 'WORKSPACE' AND m.scope = 'WORKSPACE'
                  AND d.kind = 'tool_rule' AND d.state = 'accepted'
                  AND m.owner_id = ?2 AND m.session_id IS NULL AND m.external_scope IS NULL
            ), eligible AS (
                -- RFC 3339 has a variable-length fraction. Convert only the
                -- whole second to UTC; SQLite dates would round nanoseconds.
                SELECT memory_id, MAX(
                    datetime(substr(ts, 1, 19) || zone) ||
                    substr((CASE WHEN substr(ts, 20, 1) = '.'
                                 THEN substr(ts, 21, length(ts) - length(zone) - 20)
                                 ELSE '' END) || '000000000', 1, 9)
                ) AS newest
                FROM scoped
                GROUP BY memory_id
            )
            SELECT memory_id FROM eligible
            WHERE memory_id IN (
                SELECT memory_id FROM eligible ORDER BY newest DESC, memory_id LIMIT ?3
            ) OR memory_id IN (SELECT value FROM json_each(?4))
            ORDER BY newest DESC, memory_id
            "#,
        )
        .bind(workspace_id)
        .bind(owner.0.to_string())
        .bind(i64::try_from(limit)?)
        .bind(serde_json::to_string(&recalled)?)
        .fetch_all(&self.pool)
        .await?;
        ids.into_iter()
            .map(|id| Ok(MemoryId(Uuid::parse_str(&id)?)))
            .collect()
    }

    async fn persist_memory_deposition_run(
        &self,
        run: MemoryDepositionRunSummary,
    ) -> Result<MemoryDepositionRunSummary> {
        let mut tx = self.pool.begin().await?;
        persist_deposition_run_tx(&mut tx, &run).await?;
        tx.commit().await?;
        Ok(run)
    }

    async fn list_latest_memory_deposition_runs(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionRunSummary>> {
        let rows = sqlx::query(
            r#"
            SELECT
                run_id, workspace_id, trigger, source_sequence_start, source_sequence_end,
                proposed_count, skipped_count, degraded_count, degraded_reason, duplicate_count,
                created_at, session_id
            FROM memory_deposition_runs
            WHERE workspace_id = ?1
            ORDER BY created_at DESC, run_id DESC
            LIMIT ?2
            "#,
        )
        .bind(workspace_id)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(map_memory_deposition_run_row)
            .collect()
    }

    async fn count_committed_memory_importance_tags(&self, workspace_id: &str) -> Result<u32> {
        let row = sqlx::query(
            r#"
            SELECT COUNT(*) AS count
            FROM memory_importance_records
            WHERE workspace_id = ?1
              AND review_state IN ('committed', 'overridden')
            "#,
        )
        .bind(workspace_id)
        .fetch_one(&self.pool)
        .await?;

        Ok(row.get::<i64, _>("count") as u32)
    }

    async fn count_deposition_candidates_by_state(
        &self,
        workspace_id: &str,
        since: OffsetDateTime,
        until: OffsetDateTime,
    ) -> Result<MemoryDepositionStateCounts> {
        let rows = sqlx::query(
            r#"
            SELECT state,
                   COUNT(*) AS count,
                   SUM(CASE WHEN state = 'accepted' AND accepted_memory_id IS NOT NULL THEN 1 ELSE 0 END) AS accepted_write_count
            FROM memory_deposition_candidates
            WHERE workspace_id = ?1
              AND created_at >= ?2
              AND created_at <= ?3
            GROUP BY state
            "#,
        )
        .bind(workspace_id)
        .bind(format_timestamp(since)?)
        .bind(format_timestamp(until)?)
        .fetch_all(&self.pool)
        .await?;

        let mut counts = MemoryDepositionStateCounts::default();
        for row in rows {
            let count = row.get::<i64, _>("count") as u32;
            match row.get::<&str, _>("state") {
                "proposed" => counts.proposed_count = count,
                "accepted" => {
                    counts.accepted_write_count = row
                        .get::<Option<i64>, _>("accepted_write_count")
                        .unwrap_or(0) as u32;
                }
                "rejected" => counts.rejected_count = count,
                "skipped" => counts.skipped_count = count,
                "degraded" => counts.degraded_count = count,
                _ => {}
            }
        }
        Ok(counts)
    }
}

pub(super) fn map_memory_row(row: sqlx::sqlite::SqliteRow) -> Result<MemoryRecord> {
    map_memory_row_ref(&row)
}

fn map_memory_row_ref(row: &sqlx::sqlite::SqliteRow) -> Result<MemoryRecord> {
    Ok(MemoryRecord {
        memory_id: MemoryId(Uuid::parse_str(row.get::<&str, _>("memory_id"))?),
        workspace_id: row.get("workspace_id"),
        scope: parse_memory_scope(row.get::<&str, _>("scope"))?,
        session_id: row
            .get::<Option<String>, _>("session_id")
            .map(|value| Uuid::parse_str(&value))
            .transpose()?
            .map(SessionId),
        source_task_id: row
            .get::<Option<String>, _>("source_task_id")
            .map(|value| Uuid::parse_str(&value))
            .transpose()?
            .map(TaskId),
        title: row.get("title"),
        content: row.get("content"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
        authority_level: row
            .get::<Option<String>, _>("authority_level")
            .as_deref()
            .map(zen_agent_domain::MemoryAuthorityLevel::parse_canonical)
            .transpose()?
            .unwrap_or_default(),
        external_scope: row.get::<Option<String>, _>("external_scope"),
    })
}

fn map_memory_deposition_candidate_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<MemoryDepositionCandidate> {
    let source_event_ids = serde_json::from_str(row.get::<&str, _>("source_event_ids_json"))?;
    let candidate = MemoryDepositionCandidate {
        candidate_id: MemoryDepositionCandidateId(Uuid::parse_str(
            row.get::<&str, _>("candidate_id"),
        )?),
        workspace_id: row.get("workspace_id"),
        scope: parse_memory_scope(row.get::<&str, _>("scope"))?,
        kind: parse_memory_deposition_kind(row.get::<&str, _>("kind"))?,
        state: parse_memory_deposition_state(row.get::<&str, _>("state"))?,
        source: parse_memory_deposition_source(row.get::<&str, _>("source"))?,
        rule_sub_key: row.get("rule_sub_key"),
        duplicate_key: row.get("duplicate_key"),
        title_preview: row.get("title_preview"),
        content_preview: row.get("content_preview"),
        confidence_label: row.get("confidence_label"),
        importance_signal: row
            .get::<Option<String>, _>("importance_signal")
            .as_deref()
            .map(parse_memory_importance_signal)
            .transpose()?,
        reason: row.get("reason"),
        source_event_ids,
        source_sequence_start: row.get("source_sequence_start"),
        source_sequence_end: row.get("source_sequence_end"),
        skip_reason: row
            .get::<Option<String>, _>("skip_reason")
            .as_deref()
            .map(parse_memory_deposition_skip_reason)
            .transpose()?,
        degraded_reason: row
            .get::<Option<String>, _>("degraded_reason")
            .as_deref()
            .map(parse_memory_deposition_degraded_reason)
            .transpose()?,
        accepted_memory_id: row
            .get::<Option<String>, _>("accepted_memory_id")
            .map(|value| Uuid::parse_str(&value))
            .transpose()?
            .map(MemoryId),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    };
    candidate.validate()?;
    Ok(candidate)
}

fn map_memory_deposition_run_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<MemoryDepositionRunSummary> {
    let summary = MemoryDepositionRunSummary {
        run_id: MemoryDepositionRunId(Uuid::parse_str(row.get::<&str, _>("run_id"))?),
        session_id: row
            .get::<Option<String>, _>("session_id")
            .map(|id| Uuid::parse_str(&id).map(SessionId))
            .transpose()?,
        workspace_id: row.get("workspace_id"),
        trigger: row.get("trigger"),
        source_sequence_start: row.get("source_sequence_start"),
        source_sequence_end: row.get("source_sequence_end"),
        proposed_count: row.get::<i64, _>("proposed_count") as u32,
        skipped_count: row.get::<i64, _>("skipped_count") as u32,
        degraded_count: row.get::<i64, _>("degraded_count") as u32,
        degraded_reason: row
            .get::<Option<String>, _>("degraded_reason")
            .as_deref()
            .map(parse_memory_deposition_degraded_reason)
            .transpose()?,
        duplicate_count: row.get::<i64, _>("duplicate_count") as u32,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    };
    summary.validate()?;
    Ok(summary)
}

fn map_memory_importance_record_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<MemoryImportanceRecord> {
    let record = MemoryImportanceRecord {
        workspace_id: row.get("workspace_id"),
        memory_id: MemoryId(Uuid::parse_str(row.get::<&str, _>("memory_id"))?),
        tag: parse_memory_importance_tag(row.get::<&str, _>("tag"))?,
        signal: parse_memory_importance_signal(row.get::<&str, _>("signal"))?,
        source: parse_memory_importance_source(row.get::<&str, _>("source"))?,
        review_state: parse_memory_importance_review_state(row.get::<&str, _>("review_state"))?,
        operator_note: row.get("operator_note"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    };
    record.validate()?;
    Ok(record)
}

fn parse_memory_scope(value: &str) -> Result<MemoryScope> {
    match value {
        "USER" => Ok(MemoryScope::User),
        "WORKSPACE" => Ok(MemoryScope::Workspace),
        "SESSION" => Ok(MemoryScope::Session),
        _ => Err(anyhow!("unknown memory scope: {value}")),
    }
}

fn parse_memory_importance_tag(value: &str) -> Result<MemoryImportanceTag> {
    match value {
        "high" => Ok(MemoryImportanceTag::High),
        "medium" => Ok(MemoryImportanceTag::Medium),
        "low" => Ok(MemoryImportanceTag::Low),
        other => Err(anyhow!("invalid memory importance tag: {other}")),
    }
}

fn parse_memory_importance_signal(value: &str) -> Result<MemoryImportanceSignal> {
    match value {
        "explicit_user_edict" => Ok(MemoryImportanceSignal::ExplicitUserEdict),
        "repeated_tool_failure" => Ok(MemoryImportanceSignal::RepeatedToolFailure),
        "stable_workspace_decision" => Ok(MemoryImportanceSignal::StableWorkspaceDecision),
        other => Err(anyhow!(
            "invalid memory deposition importance_signal: {other}"
        )),
    }
}

fn parse_memory_importance_source(value: &str) -> Result<MemoryImportanceSource> {
    match value {
        "deposition_accepted" => Ok(MemoryImportanceSource::DepositionAccepted),
        "operator_override" => Ok(MemoryImportanceSource::OperatorOverride),
        "heuristic_extract" => Ok(MemoryImportanceSource::HeuristicExtract),
        other => Err(anyhow!("invalid memory importance source: {other}")),
    }
}

fn parse_memory_importance_review_state(value: &str) -> Result<MemoryImportanceReviewState> {
    match value {
        "proposed" => Ok(MemoryImportanceReviewState::Proposed),
        "committed" => Ok(MemoryImportanceReviewState::Committed),
        "rejected" => Ok(MemoryImportanceReviewState::Rejected),
        "overridden" => Ok(MemoryImportanceReviewState::Overridden),
        other => Err(anyhow!("invalid memory importance review_state: {other}")),
    }
}

fn parse_memory_deposition_kind(value: &str) -> Result<MemoryDepositionKind> {
    match value {
        "preference" => Ok(MemoryDepositionKind::Preference),
        "decision" => Ok(MemoryDepositionKind::Decision),
        "commitment" => Ok(MemoryDepositionKind::Commitment),
        "tool_rule" => Ok(MemoryDepositionKind::ToolRule),
        "project_fact" => Ok(MemoryDepositionKind::ProjectFact),
        _ => Err(anyhow!("unknown memory deposition kind: {value}")),
    }
}

fn parse_memory_deposition_state(value: &str) -> Result<MemoryDepositionState> {
    match value {
        "proposed" => Ok(MemoryDepositionState::Proposed),
        "accepted" => Ok(MemoryDepositionState::Accepted),
        "rejected" => Ok(MemoryDepositionState::Rejected),
        "skipped" => Ok(MemoryDepositionState::Skipped),
        "degraded" => Ok(MemoryDepositionState::Degraded),
        _ => Err(anyhow!("unknown memory deposition state: {value}")),
    }
}

fn parse_memory_deposition_source(value: &str) -> Result<MemoryDepositionSource> {
    match value {
        "runtime_event_range" => Ok(MemoryDepositionSource::RuntimeEventRange),
        "tool_outcome" => Ok(MemoryDepositionSource::ToolOutcome),
        "learning_promotion" => Ok(MemoryDepositionSource::LearningPromotion),
        "operator_request" => Ok(MemoryDepositionSource::OperatorRequest),
        _ => Err(anyhow!("unknown memory deposition source: {value}")),
    }
}

fn parse_memory_deposition_skip_reason(value: &str) -> Result<MemoryDepositionSkipReason> {
    match value {
        "policy_disabled" => Ok(MemoryDepositionSkipReason::PolicyDisabled),
        "low_confidence" => Ok(MemoryDepositionSkipReason::LowConfidence),
        "duplicate" => Ok(MemoryDepositionSkipReason::Duplicate),
        "pending_learning_intent" => Ok(MemoryDepositionSkipReason::PendingLearningIntent),
        "budget_exceeded" => Ok(MemoryDepositionSkipReason::BudgetExceeded),
        _ => Err(anyhow!("unknown memory deposition skip reason: {value}")),
    }
}

fn parse_memory_deposition_degraded_reason(value: &str) -> Result<MemoryDepositionDegradedReason> {
    match value {
        "store_unavailable" => Ok(MemoryDepositionDegradedReason::StoreUnavailable),
        "extraction_failed" => Ok(MemoryDepositionDegradedReason::ExtractionFailed),
        "validation_failed" => Ok(MemoryDepositionDegradedReason::ValidationFailed),
        "timeout" => Ok(MemoryDepositionDegradedReason::Timeout),
        "budget_exceeded" => Ok(MemoryDepositionDegradedReason::BudgetExceeded),
        "reentry_suppressed" => Ok(MemoryDepositionDegradedReason::ReentrySuppressed),
        _ => Err(anyhow!(
            "unknown memory deposition degraded reason: {value}"
        )),
    }
}

fn map_memory_evidence_chunk_row(row: sqlx::sqlite::SqliteRow) -> Result<MemoryEvidenceChunk> {
    Ok(MemoryEvidenceChunk {
        chunk_id: MemoryEvidenceChunkId(row.get("chunk_id")),
        workspace_id: row.get("workspace_id"),
        normalized_content: row.get("normalized_content"),
        content_byte_count: row.get::<i64, _>("content_byte_count") as usize,
        chunk_index: row.get::<i64, _>("chunk_index") as u32,
        score: row.get::<i64, _>("score") as u8,
        lifecycle_state: parse_memory_evidence_lifecycle_state(row.get("lifecycle_state"))?,
        review_state: parse_memory_evidence_review_state(row.get("review_state"))?,
        provenance: MemoryEvidenceProvenance {
            source_kind: parse_memory_evidence_source_kind(row.get("source_kind"))?,
            source_identity: row.get("source_identity"),
            source_session_id: row
                .get::<Option<String>, _>("source_session_id")
                .map(|value| Uuid::parse_str(&value))
                .transpose()?
                .map(SessionId),
            source_task_id: row
                .get::<Option<String>, _>("source_task_id")
                .map(|value| Uuid::parse_str(&value))
                .transpose()?
                .map(TaskId),
            source_goal_id: row.get("source_goal_id"),
            source_tool_call_id: row.get("source_tool_call_id"),
            source_channel_id: row.get("source_channel_id"),
            source_runtime_event_id: row.get("source_runtime_event_id"),
            captured_at: parse_timestamp(row.get::<&str, _>("captured_at"))?,
            normalization_version: row.get("normalization_version"),
        },
        drop_reason: row.get("drop_reason"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_memory_evidence_source_link_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<MemoryEvidenceSourceLink> {
    Ok(MemoryEvidenceSourceLink {
        chunk_id: MemoryEvidenceChunkId(row.get("chunk_id")),
        source_kind: parse_memory_evidence_source_kind(row.get("source_kind"))?,
        source_identity: row.get("source_identity"),
        source_detail_json: row.get("source_detail_json"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

fn parse_memory_evidence_source_kind(value: &str) -> Result<MemoryEvidenceSourceKind> {
    match value {
        "RUNTIME_EVENT" => Ok(MemoryEvidenceSourceKind::RuntimeEvent),
        "TRANSCRIPT_ITEM" => Ok(MemoryEvidenceSourceKind::TranscriptItem),
        "TOOL_OUTPUT_PROJECTION" => Ok(MemoryEvidenceSourceKind::ToolOutputProjection),
        "CHANNEL_MESSAGE" => Ok(MemoryEvidenceSourceKind::ChannelMessage),
        "LEARNING_INTENT_ROUTE_RESULT" => Ok(MemoryEvidenceSourceKind::LearningIntentRouteResult),
        "MANUAL" => Ok(MemoryEvidenceSourceKind::Manual),
        _ => Err(anyhow!("unknown memory evidence source kind: {value}")),
    }
}

fn parse_memory_evidence_lifecycle_state(value: &str) -> Result<MemoryEvidenceLifecycleState> {
    match value {
        "ADMITTED" => Ok(MemoryEvidenceLifecycleState::Admitted),
        "DROPPED" => Ok(MemoryEvidenceLifecycleState::Dropped),
        "BUFFERED" => Ok(MemoryEvidenceLifecycleState::Buffered),
        "SEALED" => Ok(MemoryEvidenceLifecycleState::Sealed),
        _ => Err(anyhow!("unknown memory evidence lifecycle_state: {value}")),
    }
}

fn parse_memory_evidence_review_state(value: &str) -> Result<MemoryEvidenceReviewState> {
    match value {
        "ACCEPTED" => Ok(MemoryEvidenceReviewState::Accepted),
        "PENDING_REVIEW" => Ok(MemoryEvidenceReviewState::PendingReview),
        "REJECTED" => Ok(MemoryEvidenceReviewState::Rejected),
        _ => Err(anyhow!("unknown memory evidence review_state: {value}")),
    }
}

struct LifecycleFilterFlags {
    admitted: bool,
    dropped: bool,
    buffered: bool,
    sealed: bool,
}

struct ReviewFilterFlags {
    accepted: bool,
    pending_review: bool,
    rejected: bool,
}

fn normalize_lifecycle_filters(
    states: Option<&Vec<MemoryEvidenceLifecycleState>>,
) -> LifecycleFilterFlags {
    if let Some(states) = states {
        LifecycleFilterFlags {
            admitted: states.contains(&MemoryEvidenceLifecycleState::Admitted),
            dropped: states.contains(&MemoryEvidenceLifecycleState::Dropped),
            buffered: states.contains(&MemoryEvidenceLifecycleState::Buffered),
            sealed: states.contains(&MemoryEvidenceLifecycleState::Sealed),
        }
    } else {
        LifecycleFilterFlags {
            admitted: true,
            dropped: false,
            buffered: false,
            sealed: false,
        }
    }
}

fn normalize_review_filters(states: Option<&Vec<MemoryEvidenceReviewState>>) -> ReviewFilterFlags {
    if let Some(states) = states {
        ReviewFilterFlags {
            accepted: states.contains(&MemoryEvidenceReviewState::Accepted),
            pending_review: states.contains(&MemoryEvidenceReviewState::PendingReview),
            rejected: states.contains(&MemoryEvidenceReviewState::Rejected),
        }
    } else {
        ReviewFilterFlags {
            accepted: true,
            pending_review: false,
            rejected: false,
        }
    }
}

impl SqliteRuntimeStateStore {
    async fn persist_deposition_atomic(
        &self,
        candidate: MemoryDepositionCandidate,
        accepted_memory: Option<MemoryRecord>,
        allow_review_update: bool,
    ) -> Result<zen_agent_domain::MemoryDepositionAdmissionReceipt> {
        // Admission checks and the resulting writes must share a writable snapshot.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let receipt = admit_deposition_tx(
            &mut tx,
            candidate,
            accepted_memory,
            allow_review_update,
            &self.fts_readiness,
        )
        .await?;
        tx.commit().await?;
        Ok(receipt)
    }
}

async fn resolve_memory_owner_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    memory: &MemoryRecord,
    source_event_ids: &[String],
) -> Result<zen_agent_domain::UserId> {
    if let Some(session_id) = &memory.session_id {
        if let Some(owner) =
            sqlx::query_scalar::<_, String>("SELECT owner_id FROM sessions WHERE session_id = ?1")
                .bind(session_id.0.to_string())
                .fetch_optional(&mut **tx)
                .await?
        {
            if let Ok(uuid) = Uuid::parse_str(&owner) {
                return Ok(zen_agent_domain::UserId(uuid));
            }
        }
    }
    if let Some(first_event) = source_event_ids.first() {
        if let Some(owner) = sqlx::query_scalar::<_, String>(
            "SELECT s.owner_id FROM runtime_events e JOIN sessions s ON s.session_id = e.session_id WHERE e.event_id = ?1 LIMIT 1",
        )
        .bind(first_event)
        .fetch_optional(&mut **tx)
        .await?
        {
            if let Ok(uuid) = Uuid::parse_str(&owner) {
                return Ok(zen_agent_domain::UserId(uuid));
            }
        }
    }
    if let Some(workspace_id) = memory.workspace_id.as_deref() {
        if let Some(owner) = sqlx::query_scalar::<_, String>(
            "SELECT owner_id FROM team_workspaces WHERE workspace_id = ?1 LIMIT 1",
        )
        .bind(workspace_id)
        .fetch_optional(&mut **tx)
        .await?
        {
            if let Ok(uuid) = Uuid::parse_str(&owner) {
                return Ok(zen_agent_domain::UserId(uuid));
            }
        }
    }
    Ok(zen_agent_domain::UserId::local_single_user())
}

async fn insert_memory_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    memory: &MemoryRecord,
    fts_readiness: &FtsReadinessCache,
) -> Result<()> {
    let owner = resolve_memory_owner_tx(tx, memory, &[]).await?;
    insert_memory_tx_for_owner(tx, memory, &owner, fts_readiness).await
}
async fn insert_memory_tx_for_owner(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    memory: &MemoryRecord,
    owner: &zen_agent_domain::UserId,
    fts_readiness: &FtsReadinessCache,
) -> Result<()> {
    sqlx::query(
        r#"
            INSERT INTO memories (
                memory_id,
                workspace_id,
                scope,
                session_id,
                source_task_id,
                title,
                content,
                created_at,
                updated_at,
                owner_id,
                authority_level,
                external_scope
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
    )
    .bind(memory.memory_id.0.to_string())
    .bind(memory.workspace_id.clone())
    .bind(memory.scope.as_str())
    .bind(memory.session_id.as_ref().map(|id| id.0.to_string()))
    .bind(memory.source_task_id.as_ref().map(|id| id.0.to_string()))
    .bind(memory.title.clone())
    .bind(memory.content.clone())
    .bind(format_timestamp(memory.created_at)?)
    .bind(format_timestamp(memory.updated_at)?)
    .bind(owner.0.to_string())
    .bind(memory.authority_level.as_str())
    .bind(memory.external_scope.clone())
    .execute(&mut **tx)
    .await?;

    sqlx::query("DELETE FROM memory_vector_index WHERE memory_id = ?1")
        .bind(memory.memory_id.0.to_string())
        .execute(&mut **tx)
        .await?;
    sync_memory_fts_row(tx, memory, fts_readiness).await?;
    Ok(())
}

async fn persist_deposition_run_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    run: &MemoryDepositionRunSummary,
) -> Result<()> {
    run.validate()?;
    sqlx::query(
        r#"
            INSERT OR REPLACE INTO memory_deposition_runs (
                run_id,
                workspace_id,
                trigger,
                source_sequence_start,
                source_sequence_end,
                proposed_count,
                skipped_count,
                degraded_count,
                degraded_reason,
                duplicate_count,
                created_at, session_id
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
    )
    .bind(run.run_id.0.to_string())
    .bind(run.workspace_id.clone())
    .bind(run.trigger.clone())
    .bind(run.source_sequence_start)
    .bind(run.source_sequence_end)
    .bind(i64::from(run.proposed_count))
    .bind(i64::from(run.skipped_count))
    .bind(i64::from(run.degraded_count))
    .bind(run.degraded_reason.map(|reason| reason.as_str()))
    .bind(i64::from(run.duplicate_count))
    .bind(format_timestamp(run.created_at)?)
    .bind(run.session_id.as_ref().map(|id| id.0.to_string()))
    .execute(&mut **tx)
    .await?;

    Ok(())
}

async fn resolve_candidate_owner_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    candidate: &MemoryDepositionCandidate,
    accepted_memory: Option<&MemoryRecord>,
) -> Result<zen_agent_domain::UserId> {
    if let Some(memory) = accepted_memory {
        let resolved = resolve_memory_owner_tx(tx, memory, &candidate.source_event_ids).await?;
        if resolved != zen_agent_domain::UserId::local_single_user() {
            return Ok(resolved);
        }
    }
    if let Some(first_event) = candidate.source_event_ids.first() {
        if let Some(owner) = sqlx::query_scalar::<_, String>(
            "SELECT s.owner_id FROM runtime_events e JOIN sessions s ON s.session_id = e.session_id WHERE e.event_id = ?1 LIMIT 1",
        )
        .bind(first_event)
        .fetch_optional(&mut **tx)
        .await?
        {
            if let Ok(uuid) = Uuid::parse_str(&owner) {
                return Ok(zen_agent_domain::UserId(uuid));
            }
        }
    }
    if !candidate.workspace_id.trim().is_empty() {
        if let Some(owner) = sqlx::query_scalar::<_, String>(
            "SELECT owner_id FROM team_workspaces WHERE workspace_id = ?1 LIMIT 1",
        )
        .bind(&candidate.workspace_id)
        .fetch_optional(&mut **tx)
        .await?
        {
            if let Ok(uuid) = Uuid::parse_str(&owner) {
                return Ok(zen_agent_domain::UserId(uuid));
            }
        }
    }
    Ok(zen_agent_domain::UserId::local_single_user())
}

async fn admit_deposition_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    mut candidate: MemoryDepositionCandidate,
    accepted_memory: Option<MemoryRecord>,
    allow_review_update: bool,
    fts_readiness: &FtsReadinessCache,
) -> Result<zen_agent_domain::MemoryDepositionAdmissionReceipt> {
    candidate.validate()?;
    let owner = resolve_candidate_owner_tx(tx, &candidate, accepted_memory.as_ref()).await?;
    let expected_v2 = zen_agent_domain::derive_memory_deposition_duplicate_key_v2(
        &candidate.workspace_id,
        &candidate.scope,
        candidate.kind,
        candidate.rule_sub_key.as_deref().unwrap_or_default(),
        &candidate.content_preview,
    )?;
    let expected_v3 = zen_agent_domain::derive_memory_deposition_duplicate_key_v3(
        &owner,
        &candidate.workspace_id,
        &candidate.scope,
        candidate.kind,
        candidate.rule_sub_key.as_deref().unwrap_or_default(),
        &candidate.content_preview,
    )?;
    if !allow_review_update
        && candidate.duplicate_key != expected_v2
        && candidate.duplicate_key != expected_v3
    {
        anyhow::bail!("deposition key does not match its scoped content");
    }
    // Partition MemoryScope::User duplicate keys by owner_id for Team users so distinct members
    // depositing identical preferences never collide or leak each other's candidate metadata.
    // Keep duplicate_key_version = 2 to satisfy the v0.20.1 anti-legacy-writer SQLite trigger
    // across both fresh and already-migrated databases.
    if candidate.scope == MemoryScope::User
        && owner != zen_agent_domain::UserId::local_single_user()
    {
        candidate.duplicate_key = expected_v3;
    }
    let duplicate_key_version = 2i64;
    if !allow_review_update
        && candidate.state == MemoryDepositionState::Accepted
        && accepted_memory.is_none()
    {
        anyhow::bail!("accepted deposition requires an atomic memory write");
    }
    let source_event_ids_json = serde_json::to_string(&candidate.source_event_ids)?;

    let write = sqlx::query(
            r#"
            INSERT INTO memory_deposition_candidates (
                candidate_id,
                workspace_id,
                scope,
                kind,
                state,
                source,
                rule_sub_key,
                duplicate_key,
                title_preview,
                content_preview,
                confidence_label,
                importance_signal,
                reason,
                source_event_ids_json,
                source_sequence_start,
                source_sequence_end,
                skip_reason,
                degraded_reason,
                accepted_memory_id,
                created_at,
                updated_at,
                duplicate_key_version
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)
            ON CONFLICT DO NOTHING
            "#,
        )
        .bind(candidate.candidate_id.0.to_string())
        .bind(candidate.workspace_id.clone())
        .bind(candidate.scope.as_str())
        .bind(candidate.kind.as_str())
        .bind(if accepted_memory.is_some() { "proposed" } else { candidate.state.as_str() })
        .bind(candidate.source.as_str())
        .bind(candidate.rule_sub_key.clone())
        .bind(candidate.duplicate_key.clone())
        .bind(candidate.title_preview.clone())
        .bind(candidate.content_preview.clone())
        .bind(candidate.confidence_label.clone())
        .bind(candidate.importance_signal.map(|signal| signal.as_str().to_owned()))
        .bind(candidate.reason.clone())
        .bind(source_event_ids_json)
        .bind(candidate.source_sequence_start)
        .bind(candidate.source_sequence_end)
        .bind(candidate.skip_reason.map(|reason| reason.as_str().to_owned()))
        .bind(candidate.degraded_reason.map(|reason| reason.as_str().to_owned()))
        .bind(if accepted_memory.is_some() { None } else { candidate.accepted_memory_id.as_ref().map(|id| id.0.to_string()) })
        .bind(format_timestamp(candidate.created_at)?)
        .bind(format_timestamp(candidate.updated_at)?)
        .bind(duplicate_key_version)
        .execute(&mut **tx)
        .await?;

    let inserted = write.rows_affected() == 1;
    if inserted {
        if let Some(memory) = accepted_memory {
            if candidate.state != MemoryDepositionState::Accepted
                || candidate.accepted_memory_id.as_ref() != Some(&memory.memory_id)
                || candidate.title_preview != memory.title
                || candidate.content_preview != memory.content
                || candidate.scope != memory.scope
                || (candidate.scope == MemoryScope::Workspace
                    && memory.workspace_id.as_deref() != Some(candidate.workspace_id.as_str()))
            {
                anyhow::bail!("accepted memory does not match deposition candidate");
            }
            memory.validate()?;
            insert_memory_tx_for_owner(tx, &memory, &owner, fts_readiness).await?;
            sqlx::query("UPDATE memory_deposition_candidates SET state='accepted', accepted_memory_id=?1 WHERE candidate_id=?2 AND state='proposed'")
                    .bind(memory.memory_id.0.to_string()).bind(candidate.candidate_id.0.to_string()).execute(&mut **tx).await?;
        }
    } else if allow_review_update {
        sqlx::query("UPDATE memory_deposition_candidates SET state=?1, importance_signal=?2, skip_reason=?3, degraded_reason=?4, accepted_memory_id=?5, updated_at=?6 WHERE candidate_id=?7 AND duplicate_key=?8 AND state='proposed'")
                .bind(candidate.state.as_str())
                .bind(candidate.importance_signal.map(|signal| signal.as_str().to_owned()))
                .bind(candidate.skip_reason.map(|reason| reason.as_str().to_owned()))
                .bind(candidate.degraded_reason.map(|reason| reason.as_str().to_owned()))
                .bind(candidate.accepted_memory_id.as_ref().map(|id| id.0.to_string()))
                .bind(format_timestamp(candidate.updated_at)?)
                .bind(candidate.candidate_id.0.to_string()).bind(&candidate.duplicate_key)
                .execute(&mut **tx).await?;
    }
    let row = sqlx::query("SELECT * FROM memory_deposition_candidates WHERE duplicate_key=?1")
        .bind(&candidate.duplicate_key)
        .fetch_one(&mut **tx)
        .await?;
    let canonical = map_memory_deposition_candidate_row(row)?;
    Ok(zen_agent_domain::MemoryDepositionAdmissionReceipt {
        candidate: canonical,
        inserted,
    })
}

fn map_archivist_progress(
    row: sqlx::sqlite::SqliteRow,
) -> Result<zen_agent_domain::MemoryArchivistProgress> {
    Ok(zen_agent_domain::MemoryArchivistProgress {
        workspace_id: row.get("workspace_id"),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        scanned_through_sequence: row.get("scanned_through_sequence"),
        pending_through_sequence: row.get("pending_through_sequence"),
        revision: u64::try_from(row.get::<i64, _>("revision"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

#[cfg(test)]
mod v0304_memory_tests {
    use super::*;
    use zen_agent_domain::{MemoryAuthorityLevel, MemoryId};

    #[tokio::test]
    async fn memory_store_persists_authority_level_and_external_scope_and_migrates_legacy_rows(
    ) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}",
            dir.path()
                .join("memory-v0304.db")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        sqlx::query("DROP INDEX IF EXISTS idx_memories_workspace_external_scope")
            .execute(&store.pool)
            .await?;
        sqlx::query("ALTER TABLE memories DROP COLUMN authority_level")
            .execute(&store.pool)
            .await?;
        sqlx::query("ALTER TABLE memories DROP COLUMN external_scope")
            .execute(&store.pool)
            .await?;
        let legacy_id = Uuid::new_v4();
        let now = format_timestamp(OffsetDateTime::UNIX_EPOCH)?;
        sqlx::query(
            "INSERT INTO memories (memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at, owner_id) VALUES (?1, NULL, 'USER', NULL, NULL, 'legacy', 'legacy body', ?2, ?3, ?4)",
        )
        .bind(legacy_id.to_string())
        .bind(&now)
        .bind(&now)
        .bind(zen_agent_domain::UserId::local_single_user().0.to_string())
        .execute(&store.pool)
        .await?;
        drop(store);

        let reopened = SqliteRuntimeStateStore::connect(&url).await?;
        let legacy = reopened
            .get_memory(&MemoryId(legacy_id))
            .await?
            .expect("legacy row must remain readable after migration");
        assert_eq!(
            legacy.authority_level,
            MemoryAuthorityLevel::AdvisoryPreference
        );
        assert_eq!(legacy.external_scope, None);

        let mut memory = MemoryRecord::new_workspace(
            "default".to_owned(),
            "verified".to_owned(),
            "snapshot".to_owned(),
            OffsetDateTime::now_utc(),
        );
        memory.authority_level = MemoryAuthorityLevel::VerifiedSnapshot;
        memory.external_scope = Some("project:alpha".to_owned());
        let created = reopened.create_memory(memory).await?;
        let loaded = reopened
            .get_memory(&created.memory_id)
            .await?
            .expect("created row must round-trip");
        assert_eq!(
            loaded.authority_level,
            MemoryAuthorityLevel::VerifiedSnapshot
        );
        assert_eq!(loaded.external_scope.as_deref(), Some("project:alpha"));
        Ok(())
    }

    #[tokio::test]
    async fn sqlite_delete_memory_atomically_cleans_children_fts_and_main_under_fk_on() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}",
            dir.path()
                .join("memory-delete.db")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        let foreign_keys_on: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&store.pool)
            .await?;
        assert_eq!(foreign_keys_on, 1, "PRAGMA foreign_keys must be ON");

        let now = OffsetDateTime::now_utc();
        let mut memory = MemoryRecord::new_workspace(
            "ws-delete".to_owned(),
            "Alpha delete title".to_owned(),
            "alpha delete body".to_owned(),
            now,
        );
        memory.authority_level = MemoryAuthorityLevel::VerifiedSnapshot;
        memory.external_scope = Some("project:demo".to_owned());
        let memory = store.create_memory(memory).await?;
        let memory_id = memory.memory_id.0.to_string();

        sqlx::query("INSERT INTO memory_vector_index (memory_id, workspace_id, scope, index_revision, content_terms, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")
            .bind(&memory_id)
            .bind("ws-delete")
            .bind("WORKSPACE")
            .bind(1_i64)
            .bind("alpha")
            .bind(format_timestamp(now)?)
            .execute(&store.pool)
            .await?;
        sqlx::query("INSERT INTO memory_importance_records (workspace_id, memory_id, tag, signal, source, review_state, operator_note, created_at, updated_at) VALUES (?1, ?2, 'high', 'explicit_user_edict', 'operator_override', 'committed', NULL, ?3, ?4)")
            .bind("ws-delete")
            .bind(&memory_id)
            .bind(format_timestamp(now)?)
            .bind(format_timestamp(now)?)
            .execute(&store.pool)
            .await?;
        sqlx::query("INSERT INTO memory_deposition_candidates (candidate_id, workspace_id, scope, kind, state, source, duplicate_key, duplicate_key_version, title_preview, content_preview, confidence_label, reason, source_event_ids_json, accepted_memory_id, created_at, updated_at) VALUES (?1, ?2, 'WORKSPACE', 'fact', 'accepted', 'test', ?3, 2, 't', 'c', 'high', 'test', '[]', ?4, ?5, ?6)")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind("ws-delete")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&memory_id)
            .bind(format_timestamp(now)?)
            .bind(format_timestamp(now)?)
            .execute(&store.pool)
            .await?;

        let fts_hits_before: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM memory_fts_v2 JOIN memories ON memories.memory_id=memory_fts_v2.memory_id WHERE memory_fts_v2 MATCH 'alpha' AND memories.memory_id=?1",
        )
        .bind(&memory_id)
        .fetch_one(&store.pool)
        .await?;
        assert_eq!(fts_hits_before, 1);

        assert!(store.delete_memory(&memory.memory_id).await?);
        assert!(!store.delete_memory(&memory.memory_id).await?);

        for table in [
            "memories",
            "memory_vector_index",
            "memory_importance_records",
            "memory_fts_v2",
        ] {
            let remaining: i64 = sqlx::query_scalar(&format!(
                "SELECT COUNT(*) FROM {table} WHERE memory_id = ?1"
            ))
            .bind(&memory_id)
            .fetch_one(&store.pool)
            .await?;
            assert_eq!(remaining, 0, "{table} must be empty after delete_memory");
        }
        let fts_hits_after: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM memory_fts_v2 JOIN memories ON memories.memory_id=memory_fts_v2.memory_id WHERE memory_fts_v2 MATCH 'alpha' AND memories.memory_id=?1",
        )
        .bind(&memory_id)
        .fetch_one(&store.pool)
        .await?;
        assert_eq!(fts_hits_after, 0);
        let linked_candidates: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM memory_deposition_candidates WHERE accepted_memory_id = ?1",
        )
        .bind(&memory_id)
        .fetch_one(&store.pool)
        .await?;
        assert_eq!(linked_candidates, 0);
        let cleared_candidates: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM memory_deposition_candidates WHERE workspace_id = 'ws-delete' AND accepted_memory_id IS NULL",
        )
        .fetch_one(&store.pool)
        .await?;
        assert_eq!(cleared_candidates, 1);

        let foreign_id = uuid::Uuid::new_v4().to_string();
        let foreign_owner = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO memories (memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at, owner_id, authority_level, external_scope) VALUES (?1, NULL, 'USER', NULL, NULL, 'Foreign', 'foreign', ?2, ?3, ?4, 'advisory_preference', NULL)")
            .bind(&foreign_id)
            .bind(format_timestamp(now)?)
            .bind(format_timestamp(now)?)
            .bind(&foreign_owner)
            .execute(&store.pool)
            .await?;
        sqlx::query("INSERT INTO memory_vector_index (memory_id, workspace_id, scope, index_revision, content_terms, updated_at) VALUES (?1, NULL, 'USER', 1, 'foreign', ?2)")
            .bind(&foreign_id)
            .bind(format_timestamp(now)?)
            .execute(&store.pool)
            .await?;
        sqlx::query("INSERT INTO memory_importance_records (workspace_id, memory_id, tag, signal, source, review_state, operator_note, created_at, updated_at) VALUES (?1, ?2, 'high', 'explicit_user_edict', 'operator_override', 'committed', NULL, ?3, ?4)")
            .bind("foreign-ws")
            .bind(&foreign_id)
            .bind(format_timestamp(now)?)
            .bind(format_timestamp(now)?)
            .execute(&store.pool)
            .await?;
        sqlx::query("INSERT INTO memory_deposition_candidates (candidate_id, workspace_id, scope, kind, state, source, duplicate_key, duplicate_key_version, title_preview, content_preview, confidence_label, reason, source_event_ids_json, accepted_memory_id, created_at, updated_at) VALUES (?1, 'foreign-ws', 'USER', 'fact', 'accepted', 'test', ?2, 2, 't', 'c', 'high', 'test', '[]', ?3, ?4, ?5)")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&foreign_id)
            .bind(format_timestamp(now)?)
            .bind(format_timestamp(now)?)
            .execute(&store.pool)
            .await?;
        let foreign_memory_id = MemoryId(uuid::Uuid::parse_str(&foreign_id)?);
        assert!(!store.delete_memory(&foreign_memory_id).await?);
        let foreign_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM memories WHERE memory_id = ?1")
                .bind(&foreign_id)
                .fetch_one(&store.pool)
                .await?;
        let foreign_vectors: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM memory_vector_index WHERE memory_id = ?1")
                .bind(&foreign_id)
                .fetch_one(&store.pool)
                .await?;
        let foreign_importance: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM memory_importance_records WHERE memory_id = ?1",
        )
        .bind(&foreign_id)
        .fetch_one(&store.pool)
        .await?;
        let foreign_candidates: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM memory_deposition_candidates WHERE accepted_memory_id = ?1",
        )
        .bind(&foreign_id)
        .fetch_one(&store.pool)
        .await?;
        assert_eq!(foreign_rows, 1);
        assert_eq!(foreign_vectors, 1);
        assert_eq!(foreign_importance, 1);
        assert_eq!(foreign_candidates, 1);
        Ok(())
    }
}
