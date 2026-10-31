#![cfg(feature = "local-embeddings")]
use anyhow::Result;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::LocalOnnxEmbedding;
use zen_agent_domain::{validate_vector, EmbeddingPurpose, EmbeddingRequest};
use zen_agent_ports::EmbeddingPort;

#[test]
fn actual_tokenizer_reconfiguration_preserves_tokens_without_per_call_clone() -> Result<()> {
    use tokenizers::TruncationParams;
    let mut tokenizer = tokenizers::Tokenizer::from_file(model_root().join("tokenizer.json"))
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    tokenizer.with_padding(None);
    let clone_at = Instant::now();
    for _ in 0..4 {
        std::hint::black_box(tokenizer.clone());
    }
    let clone_us = clone_at.elapsed().as_micros();
    let configure_at = Instant::now();
    for _ in 0..4 {
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: 512,
                ..Default::default()
            }))
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    }
    let configure_us = configure_at.elapsed().as_micros();
    println!("tokenizer four clones_us={clone_us}; four reconfigurations_us={configure_us}");
    let long = "超长中文文本用于核对截断配置在查询与正文之间切换。".repeat(80);
    for (query, text) in [
        (true, long.as_str()),
        (false, long.as_str()),
        (true, "混合 Rust SQLite 查询"),
        (false, "普通正文 passage"),
    ] {
        let mut cloned = tokenizer.clone();
        let truncation = if query {
            Some(TruncationParams {
                max_length: 512,
                ..Default::default()
            })
        } else {
            None
        };
        cloned
            .with_truncation(truncation.clone())
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        tokenizer
            .with_truncation(truncation)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let prefix = if query { "query: " } else { "passage: " };
        let input = format!("{prefix}{text}");
        let expected = cloned
            .encode(input.clone(), true)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let actual = tokenizer
            .encode(input, true)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        assert_eq!(actual.get_ids(), expected.get_ids());
        assert_eq!(actual.get_attention_mask(), expected.get_attention_mask());
        if text == long {
            assert_eq!(actual.len() <= 512, query);
        }
    }
    Ok(())
}
fn model_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/v0223-model")
}
fn lock_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packaging/embeddings/v0.22.3/model-lock.json")
}

#[tokio::test]
async fn actual_embedding_runtime_chunks_complete_unicode_body_and_embeds_variable_lengths(
) -> Result<()> {
    let runtime = LocalOnnxEmbedding::load(&model_root(), &lock_path())?;
    let body = " 中文资料 Rust identifier，核对原文。🦀 ".repeat(70);
    let chunks = runtime.chunk_passage(&body)?;
    assert!(chunks.len() > 1 && chunks.len() <= 16);
    assert_eq!(chunks.first().unwrap().start_byte, 0);
    assert_eq!(chunks.last().unwrap().end_byte as usize, body.len());
    for chunk in &chunks {
        assert_eq!(
            chunk.text,
            body[chunk.start_byte as usize..chunk.end_byte as usize]
        );
    }
    for pair in chunks.windows(2) {
        assert!(pair[1].start_byte <= pair[0].end_byte && pair[1].end_byte > pair[0].end_byte);
    }
    assert!(runtime.chunk_passage(&"资料".repeat(10000)).is_err());
    assert!(runtime.chunk_passage("").is_err());
    let passages = vec![
        "历史会话支持搜索和原文回读。".into(),
        "Dolphins live in the ocean and locate fish through echolocation.".into(),
    ];
    let batch = runtime
        .embed(
            EmbeddingRequest {
                purpose: EmbeddingPurpose::Passage,
                texts: passages,
            },
            Instant::now() + Duration::from_secs(30),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(batch.identity, *runtime.identity());
    for v in &batch.vectors {
        validate_vector(v, 384)?;
    }
    let query = runtime
        .embed(
            EmbeddingRequest {
                purpose: EmbeddingPurpose::Query,
                texts: vec!["以前聊过的话在哪里看".into()],
            },
            Instant::now() + Duration::from_secs(2),
            CancellationToken::new(),
        )
        .await?;
    let score = |v: &Vec<f32>| {
        query.vectors[0]
            .iter()
            .zip(v)
            .map(|(a, b)| a * b)
            .sum::<f32>()
    };
    assert!(score(&batch.vectors[0]) > score(&batch.vectors[1]));
    // Actual offset windows fit the prefixed model input budget without truncation.
    for texts in chunks.chunks(8) {
        runtime
            .embed(
                EmbeddingRequest {
                    purpose: EmbeddingPurpose::Passage,
                    texts: texts.iter().map(|c| c.text.clone()).collect(),
                },
                Instant::now() + Duration::from_secs(30),
                CancellationToken::new(),
            )
            .await?;
    }
    runtime
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await?;
    Ok(())
}

#[test]
fn embedding_runtime_rejects_missing_and_corrupt_artifacts_without_download() -> Result<()> {
    let empty = tempfile::tempdir()?;
    let missing = LocalOnnxEmbedding::load(empty.path(), &lock_path())
        .err()
        .expect("missing files rejected");
    assert!(missing.to_string().contains("semantic.artifact_missing"));
    let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(lock_path())?)?;
    manifest["artifacts"][0]["sha256"] = serde_json::json!("0".repeat(64));
    let bad = empty.path().join("bad-lock.json");
    std::fs::write(&bad, serde_json::to_vec(&manifest)?)?;
    let corrupt = LocalOnnxEmbedding::load(&model_root(), &bad)
        .err()
        .expect("corrupt weight rejected");
    assert!(corrupt
        .to_string()
        .contains("semantic.artifact_digest_mismatch"));
    // A complete locked weight file with no tokenizer must fail locally too.
    // This temporary hard link is created beside the model for same-volume support.
    let missing_tokenizer = tempfile::tempdir_in(model_root().parent().unwrap())?;
    std::fs::hard_link(
        model_root().join("model.onnx"),
        missing_tokenizer.path().join("model.onnx"),
    )?;
    let missing = LocalOnnxEmbedding::load(missing_tokenizer.path(), &lock_path())
        .err()
        .expect("missing tokenizer rejected");
    assert!(missing.to_string().contains("semantic.artifact_missing"));
    Ok(())
}

#[tokio::test]
async fn actual_embedding_runtime_terminates_native_long_batch_and_joins() -> Result<()> {
    let runtime = std::sync::Arc::new(LocalOnnxEmbedding::load(&model_root(), &lock_path())?);
    let input = EmbeddingRequest {
        purpose: EmbeddingPurpose::Passage,
        texts: vec!["检索旧会话并核对来源。".repeat(35); 8],
    };
    let begin = Instant::now();
    runtime
        .embed(
            input.clone(),
            begin + Duration::from_secs(30),
            CancellationToken::new(),
        )
        .await?;
    assert!(
        begin.elapsed() > Duration::from_millis(60),
        "control too fast to demonstrate in-flight cancellation"
    );
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    let r = runtime.clone();
    let task = tokio::spawn(async move {
        r.embed(input, Instant::now() + Duration::from_secs(5), c)
            .await
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while runtime.status().running != 1 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(runtime.status().running, 1);
    tokio::time::sleep(Duration::from_millis(60)).await;
    let terminated = Instant::now();
    cancel.cancel();
    assert!(task.await?.is_err());
    runtime
        .shutdown(terminated + Duration::from_secs(5))
        .await?;
    assert_eq!(runtime.status().running, 0);
    assert_eq!(
        runtime.status().cancelled_native_errors,
        1,
        "native run did not return its cancellation error"
    );
    println!(
        "actual native cancellation and join elapsed_ms={}",
        terminated.elapsed().as_millis()
    );
    Ok(())
}

#[tokio::test]
async fn actual_embedding_runtime_matches_m0_reference_similarities() -> Result<()> {
    let runtime = LocalOnnxEmbedding::load(&model_root(), &lock_path())?;
    let report_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/plans/v0.22.3/evidence/model-probe-windows.json");
    let reference: serde_json::Value = serde_json::from_slice(&std::fs::read(report_path)?)?;
    let pairs = reference["pairs"]
        .as_array()
        .or_else(|| reference["scores"].as_array())
        .expect("M0 numeric reference");
    let unrelated = "海豚生活在海洋里，使用回声定位寻找鱼群。";
    for pair in pairs {
        let q = runtime
            .embed(
                EmbeddingRequest {
                    purpose: EmbeddingPurpose::Query,
                    texts: vec![pair["query"].as_str().unwrap().into()],
                },
                Instant::now() + Duration::from_secs(2),
                CancellationToken::new(),
            )
            .await?;
        let p = runtime
            .embed(
                EmbeddingRequest {
                    purpose: EmbeddingPurpose::Passage,
                    texts: vec![pair["passage"].as_str().unwrap().into(), unrelated.into()],
                },
                Instant::now() + Duration::from_secs(5),
                CancellationToken::new(),
            )
            .await?;
        let cosine = |v: &Vec<f32>| q.vectors[0].iter().zip(v).map(|(a, b)| a * b).sum::<f32>();
        assert!((f64::from(cosine(&p.vectors[0])) - pair["same"].as_f64().unwrap()).abs() < 1e-3);
        assert!(
            (f64::from(cosine(&p.vectors[1])) - pair["unrelated"].as_f64().unwrap()).abs() < 1e-3
        );
    }
    assert_eq!(pairs.len(), 4);
    runtime
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await?;
    Ok(())
}
