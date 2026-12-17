use super::support::*;
use anyhow::{ensure, Result};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use zen_agent_adapters::{LocalOnnxEmbedding, SqliteRuntimeStateStore};
use zen_agent_app::*;
use zen_agent_domain::*;
use zen_agent_ports::*;

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn output() -> Result<PathBuf> {
    let path = std::env::var_os("ZEN_V0223_EVAL_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| repository().join("target/v0223-eval/semantic"));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}
fn load() -> Result<Arc<LocalOnnxEmbedding>> {
    let root = PathBuf::from(
        std::env::var("ZEN_V0223_MODEL_DIR")
            .map_err(|_| anyhow::anyhow!("semantic.model_dir_required"))?,
    );
    Ok(Arc::new(LocalOnnxEmbedding::load(
        &root,
        &repository().join("packaging/embeddings/v0.22.3/model-lock.json"),
    )?))
}
fn query(prompt: &str) -> MemoryRecallQuery {
    MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "eval".into(),
        session_id: None,
        scopes: vec![MemoryScope::User, MemoryScope::Workspace],
        external_scope: None,
        prompt: prompt.into(),
        limit: 5,
        char_budget: 16384,
        min_score: Some(1),
        now: OffsetDateTime::UNIX_EPOCH,
    }
}

#[derive(serde::Deserialize)]
struct LegacyCorpus {
    cases: Vec<LegacyCase>,
}
#[derive(serde::Deserialize)]
struct LegacyCase {
    id: String,
    workspace_id: String,
    query: String,
    top_k: usize,
    char_budget: usize,
    memories: Vec<LegacyFact>,
    expected_ids: Vec<String>,
    critical_exact_fact: bool,
}
#[derive(serde::Deserialize)]
struct LegacyFact {
    id: String,
    scope: String,
    workspace_id: String,
    title: String,
    content: String,
}

#[tokio::test]
async fn qualify_real_legacy_memory_corpus() -> Result<()> {
    let embedding = load()?;
    let calibration = frozen_semantic_calibration()?;
    let semantic_policy = semantic_scoring_policy(&calibration)?;
    let lexical_policy = RecallScoringPolicyV1::release_default();
    let semantic_normalizer = RecallScoreNormalizer::new(semantic_policy.clone())?;
    let lexical_normalizer = RecallScoreNormalizer::new(lexical_policy.clone())?;
    let corpus: LegacyCorpus =
        serde_json::from_str(include_str!("../fixtures/v0201_memory_recall_corpus.json"))?;
    let mut cases = Vec::new();
    let mut regressions = 0;
    for case in corpus.cases {
        let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
        let mut names = HashMap::new();
        for fact in case.memories {
            let mut record = if fact.scope == "user" {
                MemoryRecord::new_user(fact.title, fact.content, OffsetDateTime::UNIX_EPOCH)
            } else {
                MemoryRecord::new_workspace(
                    fact.workspace_id,
                    fact.title,
                    fact.content,
                    OffsetDateTime::UNIX_EPOCH,
                )
            };
            record.memory_id = MemoryId(uuid::Uuid::from_u128(names.len() as u128 + 1));
            names.insert(record.memory_id.clone(), fact.id);
            store.create_memory(record).await?;
        }
        let index = SemanticMemoryIndex::new(
            store.clone(),
            store.clone(),
            embedding.clone(),
            SemanticRecallPolicy {
                enabled: true,
                calibration: calibration.clone(),
            },
        )?;
        index
            .rebuild_committed_memory_vectors(&local_vector_scope(&case.workspace_id))
            .await?;
        let mut q = query(&case.query);
        q.workspace_id = case.workspace_id;
        q.limit = case.top_k;
        q.char_budget = case.char_budget;
        let lexical = execute_recall_fusion(
            store.as_ref(),
            None,
            q.clone(),
            false,
            &local_vector_query_context(),
        )
        .await;
        let gate =
            normalize_and_gate_recall_candidates(&lexical_normalizer, &q, lexical.candidates);
        let selected = finalize_recall_selection(
            gate.admitted,
            &Default::default(),
            &lexical_policy,
            RecallSelectionPolicy {
                top_k: q.limit,
                char_budget: q.char_budget,
            },
        );
        let lexical_ids = selected
            .selected
            .iter()
            .map(|c| names[&c.identity.0].clone())
            .collect::<Vec<_>>();
        let fused = execute_recall_fusion(
            store.as_ref(),
            Some(&index),
            q.clone(),
            true,
            &local_vector_query_context(),
        )
        .await;
        let vector = fused
            .channel_batches
            .iter()
            .find(|b| b.channel == RecallChannel::Vector)
            .expect("semantic channel");
        if q.prompt.trim().is_empty() {
            ensure!(
                vector.degraded_reason == Some(RecallChannelDegradedReason::SemanticPrivacyDenied),
                "empty query must retain privacy gate"
            );
        } else {
            ensure!(
                vector.degraded_reason.is_none(),
                "legacy case {} semantic channel degraded: {:?}",
                case.id,
                vector.degraded_reason
            );
        }
        let gate = normalize_and_gate_recall_candidates(&semantic_normalizer, &q, fused.candidates);
        let selected = finalize_recall_selection(
            gate.admitted,
            &Default::default(),
            &semantic_policy,
            RecallSelectionPolicy {
                top_k: q.limit,
                char_budget: q.char_budget,
            },
        );
        let semantic_ids = selected
            .selected
            .iter()
            .map(|c| names[&c.identity.0].clone())
            .collect::<Vec<_>>();
        let correct = |ids: &[String]| {
            if case.expected_ids.is_empty() {
                ids.is_empty()
            } else {
                case.expected_ids.iter().all(|id| ids.contains(id))
            }
        };
        if case.critical_exact_fact && correct(&lexical_ids) && !correct(&semantic_ids) {
            regressions += 1;
        }
        cases.push(serde_json::json!({"case_id":case.id,"critical_exact":case.critical_exact_fact,"lexical_correct":correct(&lexical_ids),"semantic_correct":correct(&semantic_ids),"lexical_ids":lexical_ids,"semantic_ids":semantic_ids,"expected_ids":case.expected_ids}));
    }
    ensure!(cases.len() >= 24, "legacy frozen corpus unexpectedly small");
    std::fs::write(
        output()?.join("semantic-legacy.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"actual_inference":true,"platform":std::env::consts::OS,"identity":embedding.identity(),"calibration_digest":calibration.digest()?,"critical_regressions":regressions,"cases":cases}),
        )?,
    )?;
    embedding
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await?;
    ensure!(regressions == 0, "legacy critical exact regression");
    Ok(())
}

#[tokio::test]
async fn capture_real_semantic_qualification() -> Result<()> {
    let started = Instant::now();
    let embedding = load()?;
    let cold_ms = started.elapsed().as_millis();
    let calibration = frozen_semantic_calibration()?;
    let dir = tempfile::tempdir()?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect(&format!(
            "sqlite://{}",
            dir.path().join("eval.sqlite").display()
        ))
        .await?,
    );
    let corpus: EvalCorpus =
        serde_json::from_str(include_str!("../fixtures/v0223_retrieval/holdout.json"))?;
    let mut names = HashMap::new();
    for (n, doc) in corpus
        .documents
        .iter()
        .filter(|d| d.source_kind == "memory")
        .enumerate()
    {
        let mut memory = MemoryRecord::new_workspace(
            "eval".into(),
            doc.title.clone(),
            doc.content.clone(),
            OffsetDateTime::UNIX_EPOCH,
        );
        memory.memory_id = MemoryId(uuid::Uuid::from_u128(n as u128 + 1));
        names.insert(memory.memory_id.clone(), doc.id.clone());
        store.create_memory(memory).await?;
    }
    let index = SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration: calibration.clone(),
        },
    )?;
    let rebuild = Instant::now();
    index
        .rebuild_committed_memory_vectors(&local_vector_scope("eval"))
        .await?;
    let rebuild_ms = rebuild.elapsed().as_millis();
    let policy = semantic_scoring_policy(&calibration)?;
    let semantic_normalizer = RecallScoreNormalizer::new(policy.clone())?;
    let lexical_policy = RecallScoringPolicyV1::release_default();
    let lexical_normalizer = RecallScoreNormalizer::new(lexical_policy.clone())?;
    let mut results = Vec::new();
    let (
        mut answered,
        mut synonyms,
        mut lexical_synonym_hits,
        mut semantic_synonym_hits,
        mut exact,
        mut exact_regressions,
    ) = (0, 0, 0, 0, 0, 0);
    let (mut lexical_ndcg, mut semantic_ndcg) = (0., 0.);
    for case in corpus.cases.iter().filter(|c| c.source_kind == "memory") {
        let q = query(&case.query);
        let lexical = execute_recall_fusion(
            store.as_ref(),
            None,
            q.clone(),
            false,
            &local_vector_query_context(),
        )
        .await;
        let gate =
            normalize_and_gate_recall_candidates(&lexical_normalizer, &q, lexical.candidates);
        let selected = finalize_recall_selection(
            gate.admitted,
            &Default::default(),
            &lexical_policy,
            RecallSelectionPolicy {
                top_k: 5,
                char_budget: 16384,
            },
        );
        let lexical_ids = selected
            .selected
            .iter()
            .map(|c| names[&c.identity.0].clone())
            .collect::<Vec<_>>();
        let t = Instant::now();
        let fused = execute_recall_fusion(
            store.as_ref(),
            Some(&index),
            q.clone(),
            true,
            &local_vector_query_context(),
        )
        .await;
        ensure!(
            fused
                .channel_batches
                .iter()
                .find(|b| b.channel == RecallChannel::Vector)
                .is_some_and(|b| b.degraded_reason.is_none()),
            "actual semantic channel degraded"
        );
        let gate = normalize_and_gate_recall_candidates(&semantic_normalizer, &q, fused.candidates);
        let selected = finalize_recall_selection(
            gate.admitted,
            &Default::default(),
            &policy,
            RecallSelectionPolicy {
                top_k: 5,
                char_budget: 16384,
            },
        );
        let semantic_ids = selected
            .selected
            .iter()
            .map(|c| names[&c.identity.0].clone())
            .collect::<Vec<_>>();
        let l = rank_metrics(&lexical_ids, &case.relevance, 5);
        let s = rank_metrics(&semantic_ids, &case.relevance, 5);
        if case.answerable {
            answered += 1;
            lexical_ndcg += l.ndcg_at_k;
            semantic_ndcg += s.ndcg_at_k;
        }
        if case.synonym && case.answerable {
            synonyms += 1;
            lexical_synonym_hits += usize::from(l.hit_at_k);
            semantic_synonym_hits += usize::from(s.hit_at_k);
        }
        if case.critical_exact {
            exact += 1;
            if l.hit_at_k && !s.hit_at_k {
                exact_regressions += 1;
            }
        }
        results.push(serde_json::json!({"case_id":case.case_id,"answerable":case.answerable,"synonym":case.synonym,"critical_exact":case.critical_exact,"lexical_ids":lexical_ids,"semantic_ids":semantic_ids,"lexical":l,"semantic":s,"elapsed_ms":t.elapsed().as_millis()}));
    }
    ensure!(
        answered == 60 && synonyms == 30 && exact == 15,
        "frozen memory quotas changed"
    );
    let synonym_rate = semantic_synonym_hits as f64 / synonyms as f64;
    let gain = (semantic_ndcg - lexical_ndcg) / answered as f64;
    let report = serde_json::json!({"actual_inference":true,"platform":std::env::consts::OS,"identity":embedding.identity(),"calibration_digest":calibration.digest()?,"model_load_ms":cold_ms,"rebuild_ms":rebuild_ms,"memory_holdout_cases":results.len(),"answerable":answered,"synonyms":synonyms,"lexical_synonym_hits":lexical_synonym_hits,"semantic_synonym_hits":semantic_synonym_hits,"semantic_synonym_hit_at_5":synonym_rate,"lexical_ndcg_at_5":lexical_ndcg/answered as f64,"semantic_ndcg_at_5":semantic_ndcg/answered as f64,"ndcg_gain":gain,"critical_exact":exact,"critical_regressions":exact_regressions,"cases":results});
    std::fs::write(
        output()?.join("semantic-summary.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("semantic synonym Hit@5={synonym_rate:.3}; nDCG gain={gain:.3}; exact regressions={exact_regressions}");
    embedding
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await?;
    ensure!(
        synonym_rate >= 0.8
            && semantic_synonym_hits > lexical_synonym_hits
            && gain >= 0.05
            && exact_regressions == 0,
        "semantic qualification thresholds not met"
    );
    Ok(())
}

#[tokio::test]
async fn qualify_real_semantic_capacity() -> Result<()> {
    let warmup = perf_count("ZEN_V0223_PERF_WARMUP", 3)?;
    let samples = perf_count("ZEN_V0223_PERF_SAMPLES", 20)?;
    let load_at = Instant::now();
    let embedding = load()?;
    let cold_ms = load_at.elapsed().as_millis();
    let calibration = frozen_semantic_calibration()?;
    let dir = tempfile::tempdir()?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect(&format!(
            "sqlite://{}",
            dir.path().join("capacity.sqlite").display()
        ))
        .await?,
    );
    let index = SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration,
        },
    )?;
    let target = "遇到校验异常需要先对比源文件的摘要，再重新构建索引。";
    let prompt = "源内容指纹核对失败怎么办";
    let noise = "园艺记录：清晨给院子里的植物浇水，观察叶片颜色。";
    let mut measurements = Vec::new();
    for (start, count) in [(1, 1000_u128), (1001, 10000_u128)] {
        for n in start..=count {
            let mut record = MemoryRecord::new_workspace(
                "eval".into(),
                "record".into(),
                if n == count {
                    target.into()
                } else {
                    noise.into()
                },
                OffsetDateTime::UNIX_EPOCH,
            );
            record.memory_id = MemoryId(uuid::Uuid::from_u128(n));
            store.create_memory(record).await?;
        }
        let rebuild = Instant::now();
        assert_eq!(
            index
                .rebuild_committed_memory_vectors(&local_vector_scope("eval"))
                .await?,
            count as u32
        );
        let rebuild_ms = rebuild.elapsed().as_millis();
        let first_query = Instant::now();
        index
            .query_memory_vector_candidates(query(prompt), &local_vector_query_context())
            .await?;
        let first_query_us = first_query.elapsed().as_micros() as u64;
        for _ in 0..warmup {
            index
                .query_memory_vector_candidates(query(prompt), &local_vector_query_context())
                .await?;
        }
        let mut times = Vec::new();
        for _ in 0..samples {
            let t = Instant::now();
            let hits = index
                .query_memory_vector_candidates(query(prompt), &local_vector_query_context())
                .await?;
            ensure!(
                hits.iter()
                    .take(5)
                    .any(|h| h.memory_id.0.as_u128() == count),
                "late source missing from exact semantic scan"
            );
            times.push(t.elapsed().as_micros() as u64);
        }
        let mut sorted = times.clone();
        sorted.sort_unstable();
        let p95 = sorted[(sorted.len() * 95).div_ceil(100) - 1];
        let p50 = sorted[sorted.len().div_ceil(2) - 1];
        let active = store
            .active(&SemanticPartition::workspace("eval")?)
            .await?
            .unwrap();
        ensure!(
            active.complete && active.vector_count == count as u32,
            "incomplete capacity generation"
        );
        measurements.push(serde_json::json!({"memory_count":count,"vector_windows":active.vector_count,"complete":active.complete,"warmup":warmup,"warm_queries":times.len(),"elapsed_us":times,"first_query_us":first_query_us,"p50_ms":p50 as f64/1000.,"p95_ms":p95 as f64/1000.,"rebuild_ms":rebuild_ms,"database_bytes_including_wal_shm":database_size(&dir.path().join("capacity.sqlite")),"peak_rss_bytes":peak_rss()}));
        println!(
            "capacity {count}: p95={}ms rebuild={rebuild_ms}ms",
            p95 as f64 / 1000.
        );
        if count == 1000 {
            ensure!(p95 <= 500000, "1k warm p95 exceeds 500ms");
            let mut fact = store
                .get_memory(&MemoryId(uuid::Uuid::from_u128(1000)))
                .await?
                .unwrap();
            fact.content = noise.into();
            store.update_memory(fact).await?;
            assert!(index
                .query_memory_vector_candidates(query(prompt), &local_vector_query_context())
                .await
                .is_err());
            let deleted = store
                .get_memory(&MemoryId(uuid::Uuid::from_u128(999)))
                .await?
                .unwrap();
            let raw = sqlx::SqlitePool::connect(&format!(
                "sqlite://{}",
                dir.path().join("capacity.sqlite").display()
            ))
            .await?;
            sqlx::query("DELETE FROM memories WHERE memory_id=?1")
                .bind(deleted.memory_id.0.to_string())
                .execute(&raw)
                .await?;
            assert!(store.get_memory(&deleted.memory_id).await?.is_none());
            assert!(index
                .query_memory_vector_candidates(query(prompt), &local_vector_query_context())
                .await
                .is_err());
            raw.close().await;
            let mut long = store
                .get_memory(&MemoryId(uuid::Uuid::from_u128(1)))
                .await?
                .unwrap();
            long.content = "项目运行手册要求保留审核过程和索引版本。".repeat(100);
            let windows = embedding.chunk_passage(&long.content)?.len();
            ensure!(
                windows > 1 && windows <= 16,
                "long fixture is not multi-window"
            );
            store.update_memory(long.clone()).await?;
            index
                .rebuild_committed_memory_vectors(&local_vector_scope("eval"))
                .await?;
            let active = store
                .active(&SemanticPartition::workspace("eval")?)
                .await?
                .unwrap();
            ensure!(
                active.vector_count == 998 + windows as u32 && active.complete,
                "long source not fully covered"
            );
            assert!(store.get_memory(&deleted.memory_id).await?.is_none());
            store.create_memory(deleted).await?;
            long.content = noise.into();
            store.update_memory(long).await?;
        }
    }
    let extra = MemoryRecord::new_workspace(
        "eval".into(),
        "extra".into(),
        noise.into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    store.create_memory(extra).await?;
    ensure!(
        index
            .rebuild_committed_memory_vectors(&local_vector_scope("eval"))
            .await
            .unwrap_err()
            .to_string()
            .contains("capacity"),
        "overflow must reject rebuild"
    );
    assert!(index
        .query_memory_vector_candidates(query(prompt), &local_vector_query_context())
        .await
        .is_err());
    let overlong = "项目手册要求核对原文和索引版本。".repeat(700);
    ensure!(
        overlong.len() < 64 * 1024
            && embedding
                .chunk_passage(&overlong)
                .unwrap_err()
                .to_string()
                .contains("window_capacity"),
        "overlong source must reject incomplete window coverage"
    );
    std::fs::write(
        output()?.join("semantic-capacity.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"actual_inference":true,"platform":std::env::consts::OS,"identity":embedding.identity(),"model_load_ms":cold_ms,"measurements":measurements,"overflow_rejected":true,"updated_source_invalidated":true,"deleted_source_invalidated":true,"multi_window_complete":true,"overlong_window_rejected":true,"peak_rss_bytes":peak_rss()}),
        )?,
    )?;
    embedding
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await?;
    Ok(())
}
fn perf_count(name: &str, default: usize) -> Result<usize> {
    let count = std::env::var(name)
        .ok()
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(default);
    ensure!(
        (1..=10000).contains(&count),
        "invalid performance sample count: {name}"
    );
    Ok(count)
}
pub(super) fn database_size(path: &std::path::Path) -> u64 {
    [
        path.to_owned(),
        std::path::PathBuf::from(format!("{}-wal", path.display())),
        std::path::PathBuf::from(format!("{}-shm", path.display())),
    ]
    .iter()
    .filter_map(|p| std::fs::metadata(p).ok())
    .map(|m| m.len())
    .sum()
}
#[cfg(windows)]
pub(super) fn peak_rss() -> u64 {
    #[repr(C)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            counters: *mut Counters,
            size: u32,
        ) -> i32;
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
    }
    let mut c: Counters = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<Counters>() as u32;
    if unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut c,
            std::mem::size_of::<Counters>() as u32,
        )
    } != 0
    {
        c.peak_working_set as u64
    } else {
        0
    }
}
#[cfg(not(windows))]
pub(super) fn peak_rss() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|n| n.parse::<u64>().ok())
        })
        .unwrap_or(0)
        * 1024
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
