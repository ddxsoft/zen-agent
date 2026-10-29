#![cfg(feature = "local-embeddings")]
use anyhow::{ensure, Result};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{LocalOnnxEmbedding, SqliteRuntimeStateStore};
use zen_agent_domain::*;
use zen_agent_ports::*;

#[tokio::test]
async fn live_actual_model_identity_and_sqlite_vectors() -> Result<()> {
    let root = PathBuf::from(
        std::env::var("ZEN_V0223_MODEL_DIR")
            .map_err(|_| anyhow::anyhow!("semantic.model_dir_required"))?,
    );
    let model = LocalOnnxEmbedding::load(
        &root,
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/embeddings/v0.22.3/model-lock.json"),
    )?;
    let dir = tempfile::tempdir()?;
    let store = SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        dir.path().join("live.sqlite").display()
    ))
    .await?;
    let memory = store
        .create_memory(MemoryRecord::new_workspace(
            "live".into(),
            "历史证据".into(),
            "用户希望检索之前的会话记录并读取原始消息。".into(),
            time::OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;
    let part = SemanticPartition::workspace("live")?;
    let build = store.begin_build(&part, model.identity(), 0).await?;
    let page = store.source_page(&build, None, 128).await?;
    let source = &page.rows[0];
    let chunks = model.chunk_passage(&source.memory.content)?;
    let passage = model
        .embed(
            EmbeddingRequest {
                purpose: EmbeddingPurpose::Passage,
                texts: chunks.iter().map(|c| c.text.clone()).collect(),
            },
            Instant::now() + Duration::from_secs(30),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(&passage.identity, model.identity());
    let rows = chunks
        .into_iter()
        .zip(passage.vectors)
        .enumerate()
        .map(|(n, (c, vector))| SemanticVectorRow {
            memory_id: memory.memory_id.clone(),
            chunk_no: n as u16,
            source_revision: source.source_revision,
            source_digest: source.source_digest.clone(),
            start_byte: c.start_byte,
            end_byte: c.end_byte,
            vector,
        })
        .collect::<Vec<_>>();
    store.stage_vectors(&build, &rows).await?;
    assert_eq!(store.publish(&build).await?, SemanticPublish::Activated);
    let active = store.active(&part).await?.unwrap();
    assert!(active.complete);
    let stored = store.vector_page(&active, None, 128).await?;
    let query = model
        .embed(
            EmbeddingRequest {
                purpose: EmbeddingPurpose::Query,
                texts: vec!["我想找回以前聊过的话".into()],
            },
            Instant::now() + Duration::from_secs(2),
            CancellationToken::new(),
        )
        .await?;
    let cosine = query.vectors[0]
        .iter()
        .zip(&stored.rows[0].vector)
        .map(|(a, b)| a * b)
        .sum::<f32>();
    ensure!(
        (cosine - 0.87963253).abs() < 0.001,
        "actual persisted cosine mismatch"
    );
    model
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await?;
    assert_eq!(model.status().running, 0);
    Ok(())
}
