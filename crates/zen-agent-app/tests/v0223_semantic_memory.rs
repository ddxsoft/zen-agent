use anyhow::Result;
use async_trait::async_trait;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Instant,
};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    execute_recall_fusion, normalize_and_gate_recall_candidates, semantic_scoring_policy,
    RecallScoreNormalizer, SemanticIndexBuilder, SemanticMemoryIndex, SemanticRecallPolicy,
};
use zen_agent_domain::*;
use zen_agent_ports::*;

fn identity() -> EmbeddingIdentity {
    EmbeddingIdentity {
        model_id: "fixture".into(),
        model_revision: "a".repeat(40),
        weights_sha256: "a".repeat(64),
        tokenizer_sha256: "b".repeat(64),
        dimensions: 384,
        preprocessing_revision: 1,
        chunk_revision: 1,
        pooling_revision: 1,
        runtime_revision: "fixture-1".into(),
    }
}
struct Controlled {
    identity: EmbeddingIdentity,
    calls: AtomicUsize,
    block: AtomicBool,
    healthy: AtomicBool,
    started: tokio::sync::Notify,
    release: tokio::sync::Notify,
}
impl Controlled {
    fn new() -> Self {
        Self {
            identity: identity(),
            calls: AtomicUsize::new(0),
            block: AtomicBool::new(false),
            healthy: AtomicBool::new(true),
            started: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        }
    }
}
#[async_trait]
impl EmbeddingPort for Controlled {
    fn identity(&self) -> &EmbeddingIdentity {
        &self.identity
    }
    fn is_available(&self) -> bool {
        self.healthy.load(Ordering::SeqCst)
    }
    fn chunk_passage(&self, text: &str) -> Result<Vec<EmbeddingChunk>> {
        Ok(vec![EmbeddingChunk {
            text: text.into(),
            start_byte: 0,
            end_byte: text.len() as u32,
        }])
    }
    async fn embed(
        &self,
        req: EmbeddingRequest,
        _deadline: Instant,
        cancel: CancellationToken,
    ) -> Result<EmbeddingBatch> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.started.notify_one();
        if self.block.swap(false, Ordering::SeqCst) {
            tokio::select! {_ = self.release.notified()=>{},_ = cancel.cancelled()=>anyhow::bail!("semantic.cancelled")}
        }
        Ok(EmbeddingBatch {
            identity: self.identity.clone(),
            vectors: req
                .texts
                .iter()
                .map(|text| {
                    let mut v = vec![0.; 384];
                    v[usize::from(!text.contains("target"))] = 1.;
                    v
                })
                .collect(),
        })
    }
    async fn shutdown(&self, _deadline: Instant) -> Result<()> {
        Ok(())
    }
}
async fn setup() -> Result<(
    tempfile::TempDir,
    Arc<SqliteRuntimeStateStore>,
    Arc<Controlled>,
)> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path()
            .join("state.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    Ok((
        dir,
        Arc::new(SqliteRuntimeStateStore::connect(&url).await?),
        Arc::new(Controlled::new()),
    ))
}
async fn setup_fenced_runtime() -> Result<(
    tempfile::TempDir,
    Arc<SqliteRuntimeStateStore>,
    Arc<Controlled>,
)> {
    let dir = tempfile::tempdir()?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &dir.path().join("state.sqlite"),
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    Ok((dir, Arc::new(store), Arc::new(Controlled::new())))
}

fn memory(body: &str) -> MemoryRecord {
    MemoryRecord::new_workspace(
        "own".into(),
        "fact".into(),
        body.into(),
        OffsetDateTime::now_utc(),
    )
}

#[tokio::test]
async fn builder_publishes_complete_sources_and_excludes_private_content() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    store.create_memory(memory("safe fact")).await?;
    store.create_memory(memory("api_key=private")).await?;
    let builder = SemanticIndexBuilder::new(store.clone(), embedding.clone());
    let part = SemanticPartition::workspace("own")?;
    assert_eq!(
        builder.rebuild(&part, 7, CancellationToken::new()).await?,
        SemanticPublish::Activated
    );
    let active = store.active(&part).await?.unwrap();
    assert!(active.complete);
    assert_eq!(active.vector_count, 1);
    assert_eq!(active.privacy_excluded_count, 1);
    assert_eq!(active.build.desired_nonce, 7);
    assert_eq!(embedding.calls.load(Ordering::SeqCst), 1);
    Ok(())
}
#[tokio::test]
async fn builder_cancel_keeps_active_and_singleflight_rejects_duplicate() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    store.create_memory(memory("safe fact")).await?;
    let builder = Arc::new(SemanticIndexBuilder::new(store.clone(), embedding.clone()));
    let part = SemanticPartition::workspace("own")?;
    builder.rebuild(&part, 0, CancellationToken::new()).await?;
    let previous = store.active(&part).await?.unwrap().build.generation;
    embedding.block.store(true, Ordering::SeqCst);
    let cancel = CancellationToken::new();
    let task = {
        let b = builder.clone();
        let p = part.clone();
        let c = cancel.clone();
        tokio::spawn(async move { b.rebuild(&p, 1, c).await })
    };
    embedding.started.notified().await; // The earlier notification may be stored; wait until the second call starts.
    while embedding.calls.load(Ordering::SeqCst) < 2 {
        tokio::task::yield_now().await;
    }
    assert!(builder
        .rebuild(&part, 1, CancellationToken::new())
        .await
        .is_err());
    cancel.cancel();
    assert!(task.await?.is_err());
    assert_eq!(
        store.active(&part).await?.unwrap().build.generation,
        previous
    );
    Ok(())
}

#[tokio::test]
async fn builder_concurrent_delete_never_republishes_deleted_source() -> Result<()> {
    let (dir, store, embedding) = setup().await?;
    let source = store.create_memory(memory("safe fact")).await?;
    let part = SemanticPartition::workspace("own")?;
    let builder = Arc::new(SemanticIndexBuilder::new(store.clone(), embedding.clone()));
    builder.rebuild(&part, 0, CancellationToken::new()).await?;
    embedding.block.store(true, Ordering::SeqCst);
    let task = {
        let b = builder.clone();
        let p = part.clone();
        tokio::spawn(async move { b.rebuild(&p, 1, CancellationToken::new()).await })
    };
    while embedding.calls.load(Ordering::SeqCst) < 2 {
        tokio::task::yield_now().await;
    }
    let url = format!(
        "sqlite://{}",
        dir.path()
            .join("state.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DELETE FROM memories WHERE memory_id=?1")
        .bind(source.memory_id.0.to_string())
        .execute(&raw)
        .await?;
    assert!(!store.active(&part).await?.unwrap().complete);
    embedding.release.notify_one();
    assert_eq!(task.await??, SemanticPublish::Activated);
    let active = store.active(&part).await?.unwrap();
    assert!(active.complete);
    assert_eq!(active.vector_count, 0);
    Ok(())
}

#[tokio::test]
async fn builder_user_workspace_nonce_and_identity_are_independent() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    store.create_memory(memory("workspace fact")).await?;
    store
        .create_memory(MemoryRecord::new_user(
            "user".into(),
            "user fact".into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    let builder = SemanticIndexBuilder::new(store.clone(), embedding);
    let user = SemanticPartition::parse("USER")?;
    let own = SemanticPartition::workspace("own")?;
    let (u, w) = tokio::join!(
        builder.rebuild(&user, 0, CancellationToken::new()),
        builder.rebuild(&own, 0, CancellationToken::new())
    );
    assert_eq!(u?, SemanticPublish::Activated);
    assert_eq!(w?, SemanticPublish::Activated);
    let user_gen = store.active(&user).await?.unwrap().build.generation;
    let workspace_gen = store.active(&own).await?.unwrap().build.generation;
    let mut changed = Controlled::new();
    changed.identity.tokenizer_sha256 = "c".repeat(64);
    let second = SemanticIndexBuilder::new(store.clone(), Arc::new(changed));
    second.rebuild(&own, 2, CancellationToken::new()).await?;
    let next = store.active(&own).await?.unwrap();
    assert_ne!(next.build.generation, workspace_gen);
    assert_eq!(next.build.desired_nonce, 2);
    assert_eq!(next.build.identity.tokenizer_sha256, "c".repeat(64));
    assert_eq!(
        store.active(&user).await?.unwrap().build.generation,
        user_gen
    );
    Ok(())
}

#[tokio::test]
async fn builder_sql_failure_preserves_active_and_discards_staging() -> Result<()> {
    let (dir, store, embedding) = setup().await?;
    store.create_memory(memory("safe fact")).await?;
    let builder = SemanticIndexBuilder::new(store.clone(), embedding);
    let part = SemanticPartition::workspace("own")?;
    builder.rebuild(&part, 0, CancellationToken::new()).await?;
    let previous = store.active(&part).await?.unwrap().build.generation;
    let url = format!(
        "sqlite://{}",
        dir.path()
            .join("state.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("CREATE TRIGGER simulated_disk_failure BEFORE INSERT ON semantic_memory_vectors BEGIN SELECT RAISE(ABORT,'simulated disk failure'); END").execute(&raw).await?;
    assert!(builder
        .rebuild(&part, 1, CancellationToken::new())
        .await
        .is_err());
    assert_eq!(
        store.active(&part).await?.unwrap().build.generation,
        previous
    );
    let staging: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM semantic_memory_generations WHERE state='STAGING'",
    )
    .fetch_one(&raw)
    .await?;
    assert_eq!(staging, 0);
    Ok(())
}

#[tokio::test]
async fn builder_begin_failure_reports_unhealthy_instead_of_previous_ready() -> Result<()> {
    let (dir, store, embedding) = setup().await?;
    store.create_memory(memory("safe fact")).await?;
    let part = SemanticPartition::workspace("own")?;
    let builder = SemanticIndexBuilder::new(store.clone(), embedding);
    builder.rebuild(&part, 0, CancellationToken::new()).await?;
    let raw = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        dir.path().join("state.sqlite").display()
    ))
    .await?;
    sqlx::query("CREATE TRIGGER fail_begin BEFORE INSERT ON semantic_memory_generations BEGIN SELECT RAISE(ABORT,'simulated write failure'); END").execute(&raw).await?;
    assert!(builder
        .rebuild(&part, 1, CancellationToken::new())
        .await
        .is_err());
    assert_eq!(builder.status(&part).unwrap().phase, "unhealthy");
    assert!(builder.status(&part).unwrap().reason_code.is_some());
    Ok(())
}
#[tokio::test]
async fn builder_discard_failure_reports_unhealthy_instead_of_building() -> Result<()> {
    let (dir, store, embedding) = setup().await?;
    store.create_memory(memory("safe fact")).await?;
    let part = SemanticPartition::workspace("own")?;
    let builder = SemanticIndexBuilder::new(store.clone(), embedding);
    builder.rebuild(&part, 0, CancellationToken::new()).await?;
    let previous = store.active(&part).await?.unwrap().build.generation;
    let raw = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        dir.path().join("state.sqlite").display()
    ))
    .await?;
    sqlx::query("CREATE TRIGGER fail_vector BEFORE INSERT ON semantic_memory_vectors BEGIN SELECT RAISE(ABORT,'simulated vector failure'); END").execute(&raw).await?;
    sqlx::query("CREATE TRIGGER fail_discard BEFORE UPDATE OF state ON semantic_memory_generations WHEN new.state='OBSOLETE' BEGIN SELECT RAISE(ABORT,'simulated discard failure'); END").execute(&raw).await?;
    assert!(builder
        .rebuild(&part, 1, CancellationToken::new())
        .await
        .is_err());
    assert_eq!(builder.status(&part).unwrap().phase, "unhealthy");
    assert_eq!(
        store.active(&part).await?.unwrap().build.generation,
        previous
    );
    Ok(())
}

struct Churning {
    embedding: Controlled,
    store: Arc<SqliteRuntimeStateStore>,
    id: MemoryId,
}
#[async_trait]
impl EmbeddingPort for Churning {
    fn identity(&self) -> &EmbeddingIdentity {
        self.embedding.identity()
    }
    fn chunk_passage(&self, text: &str) -> Result<Vec<EmbeddingChunk>> {
        self.embedding.chunk_passage(text)
    }
    async fn embed(
        &self,
        request: EmbeddingRequest,
        deadline: Instant,
        cancel: CancellationToken,
    ) -> Result<EmbeddingBatch> {
        let result = self.embedding.embed(request, deadline, cancel).await?;
        let mut fact = self.store.get_memory(&self.id).await?.unwrap();
        fact.content.push_str(" changed");
        self.store.update_memory(fact).await?;
        Ok(result)
    }
    async fn shutdown(&self, deadline: Instant) -> Result<()> {
        self.embedding.shutdown(deadline).await
    }
}
#[tokio::test]
async fn builder_repeated_source_changes_stop_after_three_attempts_and_back_off() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    let fact = store.create_memory(memory("safe fact")).await?;
    let part = SemanticPartition::workspace("own")?;
    let builder = SemanticIndexBuilder::new(store.clone(), embedding);
    builder.rebuild(&part, 0, CancellationToken::new()).await?;
    let old = store.active(&part).await?.unwrap().build.generation;
    let churn = Arc::new(Churning {
        embedding: Controlled::new(),
        store: store.clone(),
        id: fact.memory_id,
    });
    let builder = SemanticIndexBuilder::new(store.clone(), churn.clone());
    assert_eq!(
        builder.rebuild(&part, 1, CancellationToken::new()).await?,
        SemanticPublish::SourceChanged
    );
    assert_eq!(churn.embedding.calls.load(Ordering::SeqCst), 3);
    let active = store.active(&part).await?.unwrap();
    assert_eq!(active.build.generation, old);
    assert!(!active.complete);
    assert_eq!(builder.status(&part).unwrap().phase, "stale");
    assert_eq!(
        builder
            .rebuild(&part, 1, CancellationToken::new())
            .await
            .unwrap_err()
            .to_string(),
        "semantic.rebuild_backoff"
    );
    assert_eq!(churn.embedding.calls.load(Ordering::SeqCst), 3);
    Ok(())
}

fn calibration() -> SemanticCalibration {
    SemanticCalibration {
        identity_digest: identity().fingerprint(),
        revision: 3,
        knots: vec![(0, 0), (500_000, 0), (1_000_000, 1000)],
    }
}
fn query(prompt: &str) -> MemoryRecallQuery {
    MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "own".into(),
        session_id: None,
        scopes: vec![MemoryScope::User, MemoryScope::Workspace],
        external_scope: None,
        prompt: prompt.into(),
        limit: 5,
        char_budget: 8192,
        min_score: Some(1),
        now: OffsetDateTime::now_utc(),
    }
}

#[test]
fn index_calibration_revision_preserves_lexical_and_rejects_wrong_semantic_scores() -> Result<()> {
    let policy = semantic_scoring_policy(&calibration())?;
    let normalizer = RecallScoreNormalizer::new(policy)?;
    let mut score = RecallChannelScore {
        channel: RecallChannel::Vector,
        native_score_micros: 750000,
        score_revision: 3,
        matched_terms: vec![],
        index_revision: Some(1),
        source_digest: None,
    };
    assert_eq!(normalizer.normalize(&score).unwrap(), 500);
    score.native_score_micros = 1000001;
    assert!(normalizer.normalize(&score).is_err());
    score.channel = RecallChannel::Fts;
    score.score_revision = 2;
    score.index_revision = None;
    score.native_score_micros = 640000;
    assert_eq!(normalizer.normalize(&score).unwrap(), 640);
    assert!(zen_agent_app::calibrate_semantic_score(f32::NAN, &calibration()).is_err());
    Ok(())
}

#[tokio::test]
async fn index_cancellation_and_corruption_keep_lexical_channel_usable() -> Result<()> {
    let (dir, store, embedding) = setup().await?;
    let source = store.create_memory(memory("target")).await?;
    let index = Arc::new(SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?);
    index
        .rebuild_committed_memory_vectors(&local_vector_scope("own"))
        .await?;
    embedding.block.store(true, Ordering::SeqCst);
    let before = embedding.calls.load(Ordering::SeqCst);
    let task = {
        let i = index.clone();
        tokio::spawn(async move {
            i.load_vector_recall_channel(
                RecallChannelRequest::for_query(query("target")),
                &local_vector_query_context(),
            )
            .await
        })
    };
    while embedding.calls.load(Ordering::SeqCst) == before {
        tokio::task::yield_now().await;
    }
    task.abort();
    let _ = task.await;
    let url = format!(
        "sqlite://{}",
        dir.path()
            .join("state.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let raw = sqlx::SqlitePool::connect(&url).await?;
    for blob in [vec![0_u8; 1536], vec![0_u8; 1532], {
        let mut bytes = vec![0_u8; 1536];
        bytes[..4].copy_from_slice(&f32::NAN.to_le_bytes());
        bytes
    }] {
        sqlx::query("UPDATE semantic_memory_vectors SET vector_f32le=?")
            .bind(blob)
            .execute(&raw)
            .await?;
        let fusion = execute_recall_fusion(
            store.as_ref(),
            Some(index.as_ref()),
            query("target"),
            true,
            &local_vector_query_context(),
        )
        .await;
        let batch = fusion
            .channel_batches
            .iter()
            .find(|b| b.channel == RecallChannel::Vector)
            .unwrap();
        assert_eq!(
            batch.degraded_reason,
            Some(RecallChannelDegradedReason::SemanticIndexCorrupt)
        );
        assert!(fusion
            .candidates
            .iter()
            .any(|c| c.record.memory_id == source.memory_id));
        assert!(fusion.candidates.iter().all(|c| c
            .channel_scores
            .iter()
            .all(|s| s.channel != RecallChannel::Vector)));
    }
    Ok(())
}
#[tokio::test]
async fn index_exact_scan_hits_513_and_fuses_with_authority() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    for n in 1..=513 {
        let mut m = memory(if n == 513 {
            "target semantic fact"
        } else {
            "unrelated noise"
        });
        m.memory_id = MemoryId(uuid::Uuid::from_u128(n));
        store.create_memory(m).await?;
    }
    let index = SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding,
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?;
    assert_eq!(
        index
            .rebuild_committed_memory_vectors(&local_vector_scope("own"))
            .await?,
        513
    );
    assert_eq!(
        index
            .inspect_memory_vector_index(&local_vector_scope("own"))
            .await?,
        MemoryVectorIndexState::Ready
    );
    let hits = index
        .query_memory_vector_candidates(query("target"), &local_vector_query_context())
        .await?;
    assert_eq!(hits[0].memory_id.0.as_u128(), 513);
    let fusion = execute_recall_fusion(
        store.as_ref(),
        Some(&index),
        query("target"),
        true,
        &local_vector_query_context(),
    )
    .await;
    let policy = semantic_scoring_policy(&calibration())?;
    let normalizer = RecallScoreNormalizer::new(policy)?;
    let gate =
        normalize_and_gate_recall_candidates(&normalizer, &query("target"), fusion.candidates);
    assert!(gate
        .admitted
        .iter()
        .any(|c| c.candidate.record.memory_id.0.as_u128() == 513
            && c.candidate
                .channel_scores
                .iter()
                .any(|s| s.channel == RecallChannel::Vector && s.score_revision == 3)));
    Ok(())
}

#[tokio::test]
async fn index_two_second_timeout_preserves_lexical_evidence() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    let source = store.create_memory(memory("target")).await?;
    let index = SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?;
    index
        .rebuild_committed_memory_vectors(&local_vector_scope("own"))
        .await?;
    embedding.block.store(true, Ordering::SeqCst);
    let at = Instant::now();
    let fusion = execute_recall_fusion(
        store.as_ref(),
        Some(&index),
        query("target"),
        true,
        &local_vector_query_context(),
    )
    .await;
    assert!(
        at.elapsed() >= std::time::Duration::from_millis(1900)
            && at.elapsed() < std::time::Duration::from_secs(4)
    );
    assert_eq!(
        fusion
            .channel_batches
            .iter()
            .find(|b| b.channel == RecallChannel::Vector)
            .unwrap()
            .degraded_reason,
        Some(RecallChannelDegradedReason::IoTimeout)
    );
    assert!(fusion
        .candidates
        .iter()
        .any(|c| c.record.memory_id == source.memory_id));
    Ok(())
}
#[tokio::test]
async fn index_identity_privacy_scope_and_stale_are_enforced() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    let source = store.create_memory(memory("target")).await?;
    let mut other = memory("target");
    other.workspace_id = Some("other".into());
    let other = store.create_memory(other).await?;
    let index = SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?;
    index
        .rebuild_committed_memory_vectors(&local_vector_scope("own"))
        .await?;
    assert!(!index
        .query_memory_vector_candidates(query("target"), &local_vector_query_context())
        .await?
        .iter()
        .any(|h| h.memory_id == other.memory_id));
    let before = embedding.calls.load(Ordering::SeqCst);
    assert!(index
        .query_memory_vector_candidates(query("api_key=private"), &local_vector_query_context())
        .await
        .is_err());
    assert_eq!(embedding.calls.load(Ordering::SeqCst), before);
    let mut bad = calibration();
    bad.identity_digest = "c".repeat(64);
    let bad_index = SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding,
        SemanticRecallPolicy {
            enabled: true,
            calibration: bad,
        },
    )?;
    assert_eq!(
        bad_index
            .query_memory_vector_candidates(query("target"), &local_vector_query_context())
            .await
            .unwrap_err()
            .to_string(),
        "semantic.calibration_identity_mismatch"
    );
    let mut changed = source;
    changed.content = "changed".into();
    store.update_memory(changed).await?;
    assert_eq!(
        index
            .inspect_memory_vector_index(&local_vector_scope("own"))
            .await?,
        MemoryVectorIndexState::Stale
    );
    assert!(index
        .query_memory_vector_candidates(query("target"), &local_vector_query_context())
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn product_default_reports_semantic_disabled_without_legacy_vector_ready() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url("sqlite::memory:")
        .with_workspace_root(dir.path().to_owned())
        .build()
        .await?;
    let snapshot = app.get_readiness(Default::default()).await?;
    let check = snapshot
        .checks
        .iter()
        .find(|c| c.check_id == "memory.semantic")
        .expect("explicit semantic readiness");
    let evidence: serde_json::Value = serde_json::from_str(&check.evidence_json)?;
    assert_eq!(evidence["state"], "disabled");
    assert_eq!(snapshot.side_effects, "none");
    Ok(())
}

#[tokio::test]
async fn product_runtime_uses_injected_index_and_one_background_builder() -> Result<()> {
    let (dir, store, embedding) = setup_fenced_runtime().await?;
    let mut record = memory("target");
    record.workspace_id = Some("default".into());
    store.create_memory(record).await?;
    let index = Arc::new(SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?);
    let deps = zen_agent_app::RuntimeSemanticMemoryDeps::new(index.clone(), store.clone(), 9)
        .with_query_boundary(false, Some("local-fixture".into()));
    for _ in 0..1000 {
        assert!(deps.request_scope(&local_vector_scope("default"))?);
    }
    let cancel = CancellationToken::new();
    let worker = {
        let d = deps.clone();
        let c = cancel.clone();
        tokio::spawn(async move { d.run(c).await })
    };
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while deps.snapshot(&local_vector_scope("default")).await?["state"] != "ready" {
        assert!(Instant::now() < deadline);
        tokio::task::yield_now().await;
    }
    assert_eq!(embedding.calls.load(Ordering::SeqCst), 1);
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_sqlite_runtime_state_store((*store).clone())
        .with_workspace_root(dir.path().to_owned())
        .with_semantic_memory_deps(deps.clone())
        .build()
        .await?;
    let snapshot = app.get_readiness(Default::default()).await?;
    let check = snapshot
        .checks
        .iter()
        .find(|c| c.check_id == "memory.semantic")
        .unwrap();
    let evidence: serde_json::Value = serde_json::from_str(&check.evidence_json)?;
    assert_eq!(evidence["state"], "ready");
    assert_eq!(evidence["expected_identity"], identity().fingerprint());
    assert_eq!(evidence["desired_nonce"], 9);
    cancel.cancel();
    worker.await??;
    Ok(())
}

#[tokio::test]
async fn product_on_demand_preserves_caller_limit_with_semantic_backend() -> Result<()> {
    let (dir, store, embedding) = setup_fenced_runtime().await?;
    for n in 0..6 {
        let mut record = memory(&format!("target fact {n}"));
        record.workspace_id = Some("default".into());
        store.create_memory(record).await?;
    }
    let index = Arc::new(SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding,
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?);
    let deps = zen_agent_app::RuntimeSemanticMemoryDeps::new(index, store.clone(), 0)
        .with_query_boundary(false, Some("local-fixture".into()));
    let policy = ContextBudgetPolicy {
        memory_recall_limit: 1,
        ..ContextBudgetPolicy::default()
    };
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_sqlite_runtime_state_store((*store).clone())
        .with_workspace_root(dir.path().to_owned())
        .with_context_budget_policy(policy)
        .with_semantic_memory_deps(deps)
        .build()
        .await?;
    let result = app
        .memory()
        .recall_memory_on_demand(zen_agent_app::MemoryOnDemandRecallInput {
            workspace_id: "default".into(),
            session_id: None,
            query_text: "target".into(),
            scopes: vec!["WORKSPACE".into()],
            limit: 5,
            min_score: Some(1),
            external_scope: None,
            char_budget: 8192,
        })
        .await?;
    assert_eq!(result.selected_count, 5);
    assert_eq!(result.citations.len(), 5);
    Ok(())
}

#[tokio::test]
async fn product_readiness_preserves_unhealthy_shared_partition() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    store
        .create_memory(MemoryRecord::new_user(
            "large".into(),
            "x".repeat(65536),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    let index = Arc::new(SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding,
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?);
    let deps = zen_agent_app::RuntimeSemanticMemoryDeps::new(index, store, 0)
        .with_query_boundary(false, Some("local-fixture".into()));
    assert!(deps
        .ensure_partition(&SemanticPartition::parse("USER")?, CancellationToken::new())
        .await
        .is_err());
    let snapshot = deps.snapshot(&local_vector_scope("own")).await?;
    assert_eq!(snapshot["partitions"][0]["state"], "unhealthy");
    assert_eq!(snapshot["state"], "unhealthy");
    Ok(())
}

#[tokio::test]
async fn product_terminal_model_failure_invalidates_ready_projection_without_inference(
) -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    store.create_memory(memory("target")).await?;
    let index = Arc::new(SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?);
    index
        .rebuild_committed_memory_vectors(&local_vector_scope("own"))
        .await?;
    let deps = zen_agent_app::RuntimeSemanticMemoryDeps::new(index.clone(), store, 0)
        .with_query_boundary(false, Some("local-fixture".into()));
    assert_eq!(
        deps.snapshot(&local_vector_scope("own")).await?["state"],
        "ready"
    );
    let calls = embedding.calls.load(Ordering::SeqCst);
    embedding.healthy.store(false, Ordering::SeqCst);
    assert_eq!(
        deps.snapshot(&local_vector_scope("own")).await?["state"],
        "unhealthy"
    );
    assert!(index
        .query_memory_vector_candidates(query("target"), &local_vector_query_context())
        .await
        .is_err());
    assert_eq!(embedding.calls.load(Ordering::SeqCst), calls);
    Ok(())
}

#[tokio::test]
async fn product_nonce_change_requires_expected_generation_for_every_rebuild_entry() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    store.create_memory(memory("target")).await?;
    let index = Arc::new(SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding,
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?);
    index
        .rebuild_committed_memory_vectors(&local_vector_scope("own"))
        .await?;
    let deps = zen_agent_app::RuntimeSemanticMemoryDeps::new(index.clone(), store.clone(), 5)
        .with_query_boundary(false, Some("local-fixture".into()));
    assert_eq!(
        index
            .inspect_memory_vector_index(&local_vector_scope("own"))
            .await?,
        MemoryVectorIndexState::Stale
    );
    for part in [
        SemanticPartition::parse("USER")?,
        SemanticPartition::workspace("own")?,
    ] {
        deps.ensure_partition(&part, CancellationToken::new())
            .await?;
    }
    assert_eq!(
        index
            .inspect_memory_vector_index(&local_vector_scope("own"))
            .await?,
        MemoryVectorIndexState::Ready
    );
    index
        .rebuild_committed_memory_vectors(&local_vector_scope("own"))
        .await?;
    assert_eq!(
        store
            .active(&SemanticPartition::workspace("own")?)
            .await?
            .unwrap()
            .build
            .desired_nonce,
        5
    );
    Ok(())
}

#[tokio::test]
async fn semantic_vector_recall_isolates_external_scopes() -> Result<()> {
    let (_dir, store, embedding) = setup().await?;
    let unscoped = store.create_memory(memory("target unscoped fact")).await?;
    let mut project_a_record = memory("target project alpha fact");
    project_a_record.external_scope = Some("project:a".into());
    let project_a = store.create_memory(project_a_record).await?;
    let mut project_b_record = memory("target project beta fact");
    project_b_record.external_scope = Some("project:b".into());
    let project_b = store.create_memory(project_b_record).await?;
    let index = SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding,
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration(),
        },
    )?;
    index
        .rebuild_committed_memory_vectors(&local_vector_scope("own"))
        .await?;

    let unscoped_query = query("target");
    let unscoped_candidates = index
        .query_memory_vector_candidates(unscoped_query.clone(), &local_vector_query_context())
        .await?;
    let mut unscoped_ids: Vec<_> = unscoped_candidates
        .iter()
        .map(|candidate| candidate.memory_id.0.to_string())
        .collect();
    unscoped_ids.sort();
    assert_eq!(unscoped_ids, vec![unscoped.memory_id.0.to_string()]);
    let unscoped_channel = index
        .load_vector_recall_channel(
            RecallChannelRequest::for_query(unscoped_query),
            &local_vector_query_context(),
        )
        .await?;
    assert_eq!(unscoped_channel.hits.len(), 1);
    assert_eq!(unscoped_channel.hits[0].identity.0, unscoped.memory_id);

    let mut scoped_query = query("target");
    scoped_query.external_scope = Some("project:a".into());
    let scoped_candidates = index
        .query_memory_vector_candidates(scoped_query.clone(), &local_vector_query_context())
        .await?;
    let mut scoped_ids: Vec<_> = scoped_candidates
        .iter()
        .map(|candidate| candidate.memory_id.0.to_string())
        .collect();
    scoped_ids.sort();
    let mut expected = vec![
        unscoped.memory_id.0.to_string(),
        project_a.memory_id.0.to_string(),
    ];
    expected.sort();
    assert_eq!(scoped_ids, expected);
    assert!(!scoped_ids.contains(&project_b.memory_id.0.to_string()));
    let scoped_channel = index
        .load_vector_recall_channel(
            RecallChannelRequest::for_query(scoped_query),
            &local_vector_query_context(),
        )
        .await?;
    let mut channel_ids: Vec<_> = scoped_channel
        .hits
        .iter()
        .map(|hit| hit.identity.0 .0.to_string())
        .collect();
    channel_ids.sort();
    assert_eq!(channel_ids, expected);
    Ok(())
}

// These fixtures intentionally exercise the explicit personal/local namespace.
fn local_vector_scope(workspace: &str) -> zen_agent_domain::MemoryVectorIndexScope {
    zen_agent_domain::MemoryVectorIndexScope::new(
        zen_agent_domain::UserId::local_single_user(),
        workspace.into(),
        vec![
            zen_agent_domain::MemoryScope::User,
            zen_agent_domain::MemoryScope::Workspace,
        ],
    )
    .expect("valid local fixture scope")
}

// This fixture uses the explicit local transport and its original policy.
fn local_vector_query_context() -> zen_agent_domain::MemoryVectorQueryContext {
    zen_agent_domain::MemoryVectorQueryContext {
        policy: Default::default(),
        remote: false,
        provider_boundary_ref: None,
    }
}
