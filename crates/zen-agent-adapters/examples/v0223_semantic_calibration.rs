//! Reproducible DEV-only calibration. Never reads the holdout corpus.
use anyhow::{ensure, Result};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::LocalOnnxEmbedding;
use zen_agent_domain::*;
use zen_agent_ports::EmbeddingPort;

#[tokio::main]
async fn main() -> Result<()> {
    let root = PathBuf::from(std::env::var("ZEN_V0223_MODEL_DIR")?);
    let manifest = PathBuf::from("packaging/embeddings/v0.22.3/model-lock.json");
    let output = PathBuf::from(std::env::var("ZEN_V0223_CALIBRATION_OUTPUT")?);
    let embedding = LocalOnnxEmbedding::load(&root, &manifest)?;
    let raw = include_str!("../../zen-agent-app/tests/fixtures/v0223_retrieval/dev.json");
    let dev: serde_json::Value = serde_json::from_str(raw)?;
    ensure!(dev["split"] == "dev", "expected DEV corpus");
    let docs = dev["documents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["source_kind"] == "memory")
        .collect::<Vec<_>>();
    let mut vectors = Vec::new();
    for doc in &docs {
        let chunks = embedding.chunk_passage(doc["content"].as_str().unwrap())?;
        let batch = embedding
            .embed(
                EmbeddingRequest {
                    purpose: EmbeddingPurpose::Passage,
                    texts: chunks.into_iter().map(|c| c.text).collect(),
                },
                Instant::now() + Duration::from_secs(30),
                CancellationToken::new(),
            )
            .await?;
        vectors.push(batch.vectors);
    }
    let mut pairs = Vec::<(u32, u32)>::new();
    let mut queries = 0;
    for case in dev["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["source_kind"] == "memory")
    {
        let batch = embedding
            .embed(
                EmbeddingRequest {
                    purpose: EmbeddingPurpose::Query,
                    texts: vec![case["query"].as_str().unwrap().into()],
                },
                Instant::now() + Duration::from_secs(2),
                CancellationToken::new(),
            )
            .await?;
        for (doc, windows) in docs.iter().zip(&vectors) {
            let cosine = windows
                .iter()
                .map(|v| {
                    v.iter()
                        .zip(&batch.vectors[0])
                        .map(|(a, b)| f64::from(*a) * f64::from(*b))
                        .sum::<f64>()
                })
                .fold(-1., f64::max);
            let score = ((cosine.clamp(-1., 1.) + 1.) * 500000.).round() as u32;
            let relevant = case["relevance"]
                .get(doc["id"].as_str().unwrap())
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                > 0;
            pairs.push((score, if relevant { 990 } else { 0 }));
        }
        queries += 1;
    }
    pairs.sort_unstable_by_key(|p| p.0);
    // At most 32 empirical bins, then pooled adjacent violators. Targets remain
    // below lexical exact-match 1000; endpoints cover the whole cosine range.
    let bin_size = pairs.len().div_ceil(32);
    let mut blocks = Vec::<(u32, u64, u64)>::new();
    for bin in pairs.chunks(bin_size) {
        blocks.push((
            bin.last().unwrap().0,
            bin.iter().map(|p| u64::from(p.1)).sum(),
            bin.len() as u64,
        ));
        while blocks.len() > 1 {
            let n = blocks.len();
            let (a, b) = (blocks[n - 2], blocks[n - 1]);
            if a.1 * b.2 <= b.1 * a.2 {
                break;
            }
            blocks.pop();
            blocks.pop();
            blocks.push((b.0, a.1 + b.1, a.2 + b.2));
        }
    }
    let mut knots = vec![(0, 0)];
    for (x, total, count) in blocks {
        let y = ((total + count / 2) / count) as u16;
        if x > knots.last().unwrap().0 && x < 1000000 {
            knots.push((x, y));
        }
    }
    knots.push((1000000, 1000));
    let calibration = SemanticCalibration {
        identity_digest: embedding.identity().fingerprint(),
        revision: 3,
        knots,
    };
    calibration.validate()?;
    use sha2::Digest;
    let dev_sha256 = format!("{:x}", sha2::Sha256::digest(raw.as_bytes()));
    std::fs::write(
        &output,
        serde_json::to_vec_pretty(
            &serde_json::json!({"schema_revision":1,"split":"dev","dev_sha256":dev_sha256,"queries":queries,"pairs":pairs.len(),"method":"32 empirical bins; monotonic PAV; relevant target 990; body-only passage","identity":embedding.identity(),"calibration_digest":calibration.digest()?,"calibration":calibration}),
        )?,
    )?;
    embedding
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await?;
    println!("{}", output.display());
    Ok(())
}
