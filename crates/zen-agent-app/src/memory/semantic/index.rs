use super::{calibrate_semantic_score, SemanticIndexBuilder};
use crate::memory::privacy::{evaluate_embedding_query_privacy, EmbeddingQueryPrivacyInput};
use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Clone)]
pub struct SemanticRecallPolicy {
    pub enabled: bool,
    pub calibration: SemanticCalibration,
}
pub struct SemanticMemoryIndex {
    team_budget: std::sync::RwLock<Option<Arc<dyn BudgetLedgerPort>>>,
    memory: Arc<dyn MemoryStorePort>,
    store: Arc<dyn SemanticMemoryStorePort>,
    embedding: Arc<dyn EmbeddingPort>,
    policy: SemanticRecallPolicy,
    builder: Arc<SemanticIndexBuilder>,
    demand: Arc<super::SemanticDemand>,
    desired_nonce: AtomicU64,
}
struct CancelOnDrop(CancellationToken);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
#[derive(Clone)]
struct Hit {
    row: SemanticVectorRow,
    cosine: f32,
    index_revision: u64,
}
impl SemanticMemoryIndex {
    pub fn new(
        memory: Arc<dyn MemoryStorePort>,
        store: Arc<dyn SemanticMemoryStorePort>,
        embedding: Arc<dyn EmbeddingPort>,
        policy: SemanticRecallPolicy,
    ) -> Result<Self> {
        policy.calibration.validate()?;
        embedding.identity().validate()?;
        let builder = Arc::new(SemanticIndexBuilder::new(store.clone(), embedding.clone()));
        Ok(Self {
            team_budget: std::sync::RwLock::new(None),
            memory,
            store,
            embedding,
            policy,
            builder,
            demand: Arc::new(super::SemanticDemand::default()),
            desired_nonce: AtomicU64::new(0),
        })
    }
    pub fn builder(&self) -> Arc<SemanticIndexBuilder> {
        self.builder.clone()
    }
    pub(crate) fn enable_team_budget(&self, ledger: Arc<dyn BudgetLedgerPort>) {
        *self.team_budget.write().expect("team budget lock poisoned") = Some(ledger);
    }
    pub fn demand(&self) -> Arc<super::SemanticDemand> {
        self.demand.clone()
    }
    pub fn calibration(&self) -> &SemanticCalibration {
        &self.policy.calibration
    }
    pub(crate) fn set_desired_nonce(&self, nonce: u64) {
        self.desired_nonce.store(nonce, Ordering::SeqCst);
    }
    pub fn is_available(&self) -> bool {
        self.embedding.is_available()
    }
    fn partitions(query: &MemoryRecallQuery) -> Result<Vec<SemanticPartition>> {
        let mut parts = Vec::new();
        if query.scopes.contains(&MemoryScope::User) {
            parts.push(SemanticPartition::for_owner(
                &query.owner_id,
                SemanticPartition::parse("USER")?,
            )?);
        }
        if query.scopes.contains(&MemoryScope::Workspace) {
            parts.push(SemanticPartition::for_owner(
                &query.owner_id,
                SemanticPartition::workspace(&query.workspace_id)?,
            )?);
        }
        Ok(parts)
    }
    async fn precheck(&self, parts: &[SemanticPartition]) -> Result<Vec<SemanticActive>> {
        ensure!(self.policy.enabled, "semantic.disabled");
        ensure!(self.is_available(), "semantic.unhealthy");
        ensure!(
            self.policy.calibration.identity_digest == self.embedding.identity().fingerprint(),
            "semantic.calibration_identity_mismatch"
        );
        let mut active = Vec::new();
        let mut count = 0_u64;
        for part in parts {
            let generation = self
                .store
                .active(part)
                .await?
                .ok_or_else(|| anyhow!("semantic.index_incomplete"))?;
            ensure!(generation.complete, "semantic.index_stale");
            ensure!(
                generation.build.desired_nonce == self.desired_nonce.load(Ordering::SeqCst),
                "semantic.index_stale"
            );
            ensure!(
                generation.build.identity == *self.embedding.identity(),
                "semantic.embedding_identity_mismatch"
            );
            count += u64::from(generation.vector_count);
            active.push(generation);
        }
        ensure!(
            count <= 10000 && count * 384 * 4 <= 32 * 1024 * 1024,
            "semantic.index_capacity_exceeded"
        );
        Ok(active)
    }
    async fn search(&self, query: &MemoryRecallQuery, limit: usize) -> Result<(Vec<Hit>, u32)> {
        query.validate()?;
        let privacy = evaluate_embedding_query_privacy(EmbeddingQueryPrivacyInput {
            query_text: query.prompt.clone(),
            remote: false,
            policy: ContextBudgetPolicy::default(),
            provider_boundary_ref: None,
        });
        ensure!(privacy.allowed, "semantic.query_privacy_denied");
        let parts = Self::partitions(query)?;
        let generations = self.precheck(&parts).await?;
        if parts.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let cancel = CancellationToken::new();
        let _cancel = CancelOnDrop(cancel.clone());
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut leases = Vec::new();
        let result = tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), async {
            for generation in &generations {
                leases.push(self.store.lease_active(generation).await?);
            }
            let input = EmbeddingRequest {
                purpose: EmbeddingPurpose::Query,
                texts: vec![privacy.sanitized_query.unwrap()],
            };
            let budget = self
                .team_budget
                .read()
                .map_err(|_| anyhow!("team.tokens.ledger_unavailable"))?
                .clone();
            let batch = if let Some(ledger) = budget {
                crate::team_tokens::embed_user_request(
                    ledger.as_ref(),
                    self.embedding.as_ref(),
                    query.owner_id,
                    input,
                    deadline,
                    cancel.child_token(),
                )
                .await?
            } else {
                self.embedding
                    .embed(input, deadline, cancel.child_token())
                    .await?
            };
            ensure!(
                batch.identity == *self.embedding.identity() && batch.vectors.len() == 1,
                "semantic.embedding_identity_mismatch"
            );
            validate_vector(&batch.vectors[0], batch.identity.dimensions)?;
            let vector = &batch.vectors[0];
            let mut top = Vec::<Hit>::with_capacity(limit + 128);
            let mut scanned = 0_u32;
            for generation in &leases {
                let mut cursor = None;
                let mut observed = 0;
                loop {
                    let page = self
                        .store
                        .vector_page(generation, cursor.as_deref(), 128)
                        .await?;
                    for row in page.rows {
                        observed += 1;
                        scanned += 1;
                        ensure!(scanned <= 10000, "semantic.index_capacity_exceeded");
                        let cosine = vector
                            .iter()
                            .zip(&row.vector)
                            .map(|(a, b)| f64::from(*a) * f64::from(*b))
                            .sum::<f64>() as f32;
                        ensure!(cosine.is_finite(), "semantic.vector_corrupt");
                        if let Some(existing) = top
                            .iter_mut()
                            .find(|hit| hit.row.memory_id == row.memory_id)
                        {
                            if cosine > existing.cosine {
                                existing.cosine = cosine;
                                existing.row = row;
                            }
                        } else {
                            top.push(Hit {
                                row,
                                cosine,
                                index_revision: generation.build.source_watermark.saturating_add(1),
                            });
                        }
                    }
                    top.sort_by(|a, b| {
                        b.cosine
                            .total_cmp(&a.cosine)
                            .then_with(|| a.row.memory_id.0.cmp(&b.row.memory_id.0))
                    });
                    top.truncate(limit);
                    cursor = page.next_cursor;
                    if cursor.is_none() {
                        break;
                    }
                }
                ensure!(
                    observed == generation.vector_count,
                    "semantic.index_incomplete"
                );
            }
            // Check the partition watermark once more before returning evidence.
            self.precheck(&parts).await?;
            Ok::<_, anyhow::Error>((top, scanned))
        })
        .await
        .map_err(|_| anyhow!("semantic.query_timeout"))
        .and_then(|result| result);
        for generation in leases {
            if let Some(lease) = generation.lease_id {
                let _ = self.store.release_lease(&lease).await;
            }
        }
        result
    }
}
#[async_trait]
impl MemoryVectorIndexPort for SemanticMemoryIndex {
    fn recall_scoring_policy(&self) -> Option<RecallScoringPolicyV1> {
        super::semantic_scoring_policy(&self.policy.calibration).ok()
    }
    async fn inspect_memory_vector_index(&self, workspace: &str) -> Result<MemoryVectorIndexState> {
        self.demand.request(workspace);
        if !self.policy.enabled {
            return Ok(MemoryVectorIndexState::Disabled);
        }
        let parts = vec![
            SemanticPartition::parse("USER")?,
            SemanticPartition::workspace(workspace)?,
        ];
        Ok(match self.precheck(&parts).await {
            Ok(_) => MemoryVectorIndexState::Ready,
            Err(error) => match error.to_string().as_str() {
                "semantic.index_stale" => MemoryVectorIndexState::Stale,
                "semantic.index_incomplete" => MemoryVectorIndexState::Empty,
                _ => MemoryVectorIndexState::Unavailable,
            },
        })
    }
    async fn rebuild_committed_memory_vectors(&self, workspace: &str) -> Result<u32> {
        ensure!(self.policy.enabled, "semantic.disabled");
        for part in [
            SemanticPartition::parse("USER")?,
            SemanticPartition::workspace(workspace)?,
        ] {
            ensure!(
                self.builder
                    .rebuild(
                        &part,
                        self.desired_nonce.load(Ordering::SeqCst),
                        CancellationToken::new()
                    )
                    .await?
                    == SemanticPublish::Activated,
                "semantic.index_stale"
            );
        }
        self.memory
            .count_memories_for_recall(&MemoryRecallQuery {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                workspace_id: workspace.into(),
                session_id: None,
                scopes: vec![MemoryScope::User, MemoryScope::Workspace],
                prompt: "index count".into(),
                limit: 1,
                char_budget: 1,
                min_score: None,
                now: time::OffsetDateTime::now_utc(),
            })
            .await
    }
    async fn query_memory_vector_candidates(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<Vec<MemoryVectorCandidate>> {
        let (hits, _) = self
            .search(
                &query,
                RecallChannelRequest::for_query(query.clone()).hit_limit,
            )
            .await?;
        hits.into_iter()
            .map(|hit| {
                Ok(MemoryVectorCandidate {
                    memory_id: hit.row.memory_id,
                    score: u32::from(calibrate_semantic_score(
                        hit.cosine,
                        &self.policy.calibration,
                    )?),
                    index_revision: hit.index_revision,
                    source_digest: Some(hit.row.source_digest),
                })
            })
            .collect()
    }
    async fn load_vector_recall_channel(
        &self,
        request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        request.validate()?;
        match self.search(&request.query, request.hit_limit).await {
            Ok((hits, scanned_count)) => Ok(RecallChannelBatch {
                channel: RecallChannel::Vector,
                scanned_count,
                truncated: false,
                degraded_reason: None,
                hits: hits
                    .into_iter()
                    .map(|hit| RecallChannelHit {
                        identity: MemoryIdentity(hit.row.memory_id),
                        score: RecallChannelScore {
                            channel: RecallChannel::Vector,
                            native_score_micros: ((hit.cosine.clamp(-1., 1.) + 1.) * 500_000.)
                                .round() as i64,
                            score_revision: 3,
                            matched_terms: vec![],
                            index_revision: Some(hit.index_revision),
                            source_digest: Some(hit.row.source_digest),
                        },
                    })
                    .collect(),
            }),
            Err(error) => Ok(RecallChannelBatch {
                channel: RecallChannel::Vector,
                hits: vec![],
                scanned_count: 0,
                truncated: false,
                degraded_reason: Some(degraded(&error.to_string())),
            }),
        }
    }
    async fn delete_memory_vector_index(&self, workspace: &str) -> Result<u32> {
        let mut deleted = 0;
        for part in [
            SemanticPartition::parse("USER")?,
            SemanticPartition::workspace(workspace)?,
        ] {
            deleted += self.store.retire_partition(&part).await?;
        }
        let _ = self.store.cleanup_inactive().await;
        Ok(deleted)
    }
}
fn degraded(reason: &str) -> RecallChannelDegradedReason {
    use RecallChannelDegradedReason::*;
    if reason.contains("identity") {
        SemanticIdentityMismatch
    } else if reason.contains("privacy") {
        SemanticPrivacyDenied
    } else if reason.contains("capacity") || reason.contains("budget") {
        SemanticCapacityExceeded
    } else if reason.contains("timeout") {
        IoTimeout
    } else if reason.contains("cancel") {
        SemanticCancelled
    } else if reason.contains("disabled") {
        SemanticDisabled
    } else if reason.contains("stale")
        || reason.contains("incomplete")
        || reason.contains("source_changed")
    {
        SemanticIndexIncomplete
    } else if reason.contains("vector_") || reason.contains("corrupt") {
        SemanticIndexCorrupt
    } else {
        SemanticModelNotReady
    }
}
