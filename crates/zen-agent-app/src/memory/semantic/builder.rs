use crate::memory::privacy::{
    evaluate_memory_embedding_content_privacy, MemoryEmbeddingContentPrivacyInput,
    MemoryEmbeddingContentSourceKind,
};
use anyhow::{bail, ensure, Result};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::*;
use zen_agent_ports::{EmbeddingPort, SemanticMemoryStorePort};

#[derive(Debug, Clone, serde::Serialize)]
pub struct SemanticBuildStatus {
    pub partition: String,
    pub generation: Option<String>,
    pub phase: String,
    pub source_count: u32,
    pub vector_count: u32,
    pub desired_nonce: u64,
    pub reason_code: Option<String>,
}
pub struct SemanticIndexBuilder {
    store: Arc<dyn SemanticMemoryStorePort>,
    embedding: Arc<dyn EmbeddingPort>,
    running: Mutex<HashSet<String>>,
    status: Mutex<HashMap<String, SemanticBuildStatus>>,
    backoff: Mutex<HashMap<String, Instant>>,
}
struct Flight<'a> {
    builder: &'a SemanticIndexBuilder,
    partition: String,
}
impl Drop for Flight<'_> {
    fn drop(&mut self) {
        self.builder.running.lock().unwrap().remove(&self.partition);
    }
}
impl SemanticIndexBuilder {
    pub fn new(store: Arc<dyn SemanticMemoryStorePort>, embedding: Arc<dyn EmbeddingPort>) -> Self {
        Self {
            store,
            embedding,
            running: Mutex::new(HashSet::new()),
            status: Mutex::new(HashMap::new()),
            backoff: Mutex::new(HashMap::new()),
        }
    }
    pub fn status(&self, partition: &SemanticPartition) -> Option<SemanticBuildStatus> {
        self.status.lock().unwrap().get(&partition.key).cloned()
    }
    pub async fn rebuild(
        &self,
        partition: &SemanticPartition,
        nonce: u64,
        cancel: CancellationToken,
    ) -> Result<SemanticPublish> {
        partition.validate()?;
        ensure!(
            !self
                .backoff
                .lock()
                .unwrap()
                .get(&partition.key)
                .is_some_and(|until| *until > Instant::now()),
            "semantic.rebuild_backoff"
        );
        ensure!(
            self.running.lock().unwrap().insert(partition.key.clone()),
            "semantic.build_in_progress"
        );
        let _flight = Flight {
            builder: self,
            partition: partition.key.clone(),
        };
        for _ in 0..3 {
            ensure!(!cancel.is_cancelled(), "semantic.cancelled");
            let mut status = SemanticBuildStatus {
                partition: partition.key.clone(),
                generation: None,
                phase: "building".into(),
                source_count: 0,
                vector_count: 0,
                desired_nonce: nonce,
                reason_code: None,
            };
            self.status
                .lock()
                .unwrap()
                .insert(partition.key.clone(), status.clone());
            let build = match self
                .store
                .begin_build(partition, self.embedding.identity(), nonce)
                .await
            {
                Ok(build) => build,
                Err(error) => {
                    status.phase = "unhealthy".into();
                    status.reason_code = Some("semantic.build_begin_failed".into());
                    self.status
                        .lock()
                        .unwrap()
                        .insert(partition.key.clone(), status);
                    return Err(error);
                }
            };
            status.generation = Some(build.generation.clone());
            self.status
                .lock()
                .unwrap()
                .insert(partition.key.clone(), status.clone());
            let result = self.build(&build, &cancel, &mut status).await;
            if !matches!(result, Ok(SemanticPublish::Activated)) {
                if let Err(error) = self.store.discard_build(&build).await {
                    status.phase = "unhealthy".into();
                    status.reason_code = Some("semantic.build_discard_failed".into());
                    self.status
                        .lock()
                        .unwrap()
                        .insert(partition.key.clone(), status);
                    return Err(error);
                }
            }
            let _ = self.store.cleanup_inactive().await;
            match result {
                Ok(SemanticPublish::Activated) => {
                    status.phase = "ready".into();
                    self.status
                        .lock()
                        .unwrap()
                        .insert(partition.key.clone(), status);
                    return Ok(SemanticPublish::Activated);
                }
                Ok(_) => {}
                Err(error) if error.to_string().starts_with("semantic.source_changed") => {}
                Err(error) => {
                    status.phase = if cancel.is_cancelled() {
                        "stale"
                    } else {
                        "unhealthy"
                    }
                    .into();
                    status.reason_code = Some(
                        if cancel.is_cancelled() {
                            "semantic.cancelled"
                        } else {
                            "semantic.build_failed"
                        }
                        .into(),
                    );
                    self.status
                        .lock()
                        .unwrap()
                        .insert(partition.key.clone(), status);
                    return Err(error);
                }
            }
        }
        self.backoff.lock().unwrap().insert(
            partition.key.clone(),
            Instant::now() + Duration::from_secs(60),
        );
        if let Some(status) = self.status.lock().unwrap().get_mut(&partition.key) {
            status.phase = "stale".into();
            status.reason_code = Some("semantic.source_changed".into());
        }
        Ok(SemanticPublish::SourceChanged)
    }
    async fn build(
        &self,
        build: &SemanticBuild,
        cancel: &CancellationToken,
        status: &mut SemanticBuildStatus,
    ) -> Result<SemanticPublish> {
        let mut cursor = None;
        loop {
            ensure!(!cancel.is_cancelled(), "semantic.cancelled");
            let page = self
                .store
                .source_page(build, cursor.as_deref(), 128)
                .await?;
            if !page.complete {
                return Ok(SemanticPublish::SourceChanged);
            }
            for source in page.rows {
                ensure!(!cancel.is_cancelled(), "semantic.cancelled");
                status.source_count += 1;
                let allowed =
                    evaluate_memory_embedding_content_privacy(MemoryEmbeddingContentPrivacyInput {
                        source_kind: MemoryEmbeddingContentSourceKind::CommittedMemory,
                        content: format!("{}\n{}", source.memory.title, source.memory.content),
                    })
                    .allowed;
                if !allowed {
                    self.store
                        .stage_privacy_exclusions(
                            build,
                            &[SemanticPrivacyExclusion {
                                memory_id: source.memory.memory_id,
                                source_revision: source.source_revision,
                                source_digest: source.source_digest,
                            }],
                        )
                        .await?;
                    continue;
                }
                let chunks = self.embedding.chunk_passage(&source.memory.content)?;
                ensure!(
                    !chunks.is_empty() && chunks.len() <= 16,
                    "semantic.chunk_budget_exceeded"
                );
                ensure!(
                    status.vector_count + chunks.len() as u32 <= 10000,
                    "semantic.index_capacity_exceeded"
                );
                for (batch_no, batch) in chunks.chunks(8).enumerate() {
                    let deadline = Instant::now() + Duration::from_secs(30);
                    let request = EmbeddingRequest {
                        purpose: EmbeddingPurpose::Passage,
                        texts: batch.iter().map(|c| c.text.clone()).collect(),
                    };
                    let result = tokio::select! {
                        _=cancel.cancelled()=>bail!("semantic.cancelled"),
                        result=tokio::time::timeout_at(tokio::time::Instant::from_std(deadline),self.embedding.embed(request,deadline,cancel.child_token()))=>result.map_err(|_|anyhow::anyhow!("semantic.embedding_timeout"))??,
                    };
                    ensure!(
                        result.identity == build.identity && result.vectors.len() == batch.len(),
                        "semantic.embedding_identity_mismatch"
                    );
                    let rows = batch
                        .iter()
                        .zip(result.vectors)
                        .enumerate()
                        .map(|(offset, (chunk, vector))| SemanticVectorRow {
                            memory_id: source.memory.memory_id.clone(),
                            chunk_no: (batch_no * 8 + offset) as u16,
                            source_revision: source.source_revision,
                            source_digest: source.source_digest.clone(),
                            start_byte: chunk.start_byte,
                            end_byte: chunk.end_byte,
                            vector,
                        })
                        .collect::<Vec<_>>();
                    for row in &rows {
                        validate_vector(&row.vector, build.identity.dimensions)?;
                    }
                    self.store.stage_vectors(build, &rows).await?;
                    status.vector_count += rows.len() as u32;
                }
            }
            self.status
                .lock()
                .unwrap()
                .insert(build.partition.key.clone(), status.clone());
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        ensure!(!cancel.is_cancelled(), "semantic.cancelled");
        self.store.publish(build).await
    }
}
