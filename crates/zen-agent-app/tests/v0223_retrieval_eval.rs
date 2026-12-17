#[path = "support/v0223_acceptance.rs"]
mod acceptance;
#[path = "support/v0223_history_eval.rs"]
mod history_eval;
#[cfg(feature = "local-embeddings")]
#[path = "support/v0223_history_performance.rs"]
mod history_performance;
#[path = "support/v0223_qualification_report.rs"]
mod qualification_report;
#[cfg(feature = "local-embeddings")]
#[path = "support/v0223_semantic_live.rs"]
mod semantic_live;
#[path = "support/v0223_retrieval_eval.rs"]
mod support;

use std::collections::BTreeMap;
use support::*;

#[test]
fn ranking_uses_ordered_graded_relevance_and_deduplicates() {
    let labels = BTreeMap::from([("a".to_owned(), 2), ("b".to_owned(), 1)]);
    let good = rank_metrics(&["a".into(), "b".into()], &labels, 5);
    let bad = rank_metrics(&["x".into(), "b".into()], &labels, 5);
    assert!(good.hit_at_k);
    assert!((good.ndcg_at_k - 1.0).abs() < 1e-9);
    assert!(good.ndcg_at_k > bad.ndcg_at_k);
    assert!(!rank_metrics(&[], &labels, 5).hit_at_k);
    assert_eq!(
        rank_metrics(&["a".into(), "a".into()], &labels, 5).ndcg_at_k,
        rank_metrics(&["a".into()], &labels, 5).ndcg_at_k
    );
    assert!(!rank_metrics(&["a".into()], &labels, 0).hit_at_k);
    assert_eq!(
        rank_metrics(&["a".into()], &BTreeMap::new(), 5).ndcg_at_k,
        0.0
    );
}

fn corpora() -> Vec<EvalCorpus> {
    [
        include_str!("fixtures/v0223_retrieval/dev.json"),
        include_str!("fixtures/v0223_retrieval/holdout.json"),
    ]
    .into_iter()
    .map(|raw| serde_json::from_str(raw).unwrap())
    .collect()
}

#[test]
fn frozen_corpora_reject_leakage_duplicates_and_missing_quotas() {
    let all = corpora();
    let cases: Vec<_> = all.iter().flat_map(|c| c.cases.clone()).collect();
    validate_corpus(&cases).unwrap();
    let mut duplicate = cases.clone();
    duplicate.push(cases[0].clone());
    assert!(validate_corpus(&duplicate).is_err());
    let mut leaked = cases.clone();
    leaked.last_mut().unwrap().source_family = cases[0].source_family.clone();
    assert!(validate_corpus(&leaked).is_err());
    let mut missing_quota = cases.clone();
    missing_quota.retain(|c| c.source_kind != "history");
    assert!(
        validate_corpus(&missing_quota).is_err(),
        "missing source quotas must fail"
    );
}

#[test]
fn frozen_manifest_matches_sources_labels_and_fault_catalogue() -> anyhow::Result<()> {
    use sha2::{Digest, Sha256};
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/v0223_retrieval/manifest.json"))?;
    for (name, bytes) in [
        (
            "dev.json",
            include_bytes!("fixtures/v0223_retrieval/dev.json").as_slice(),
        ),
        (
            "holdout.json",
            include_bytes!("fixtures/v0223_retrieval/holdout.json").as_slice(),
        ),
        (
            "faults.json",
            include_bytes!("fixtures/v0223_retrieval/faults.json").as_slice(),
        ),
    ] {
        assert_eq!(
            manifest["sha256"][name].as_str().unwrap(),
            format!("{:x}", Sha256::digest(bytes))
        );
    }
    let mut document_ids = std::collections::BTreeSet::new();
    for corpus in corpora() {
        assert_eq!(corpus.schema_revision, 1);
        assert!(corpus.cases.iter().all(|c| c.split == corpus.split));
        for doc in &corpus.documents {
            assert!(document_ids.insert(doc.id.clone()));
            assert!(!doc.content.trim().is_empty());
            assert!(doc.provenance.contains("synthetic"));
        }
        for case in &corpus.cases {
            for id in case.relevance.keys() {
                assert!(corpus.documents.iter().any(|d| &d.id == id
                    && d.source_family == case.source_family
                    && d.source_kind == case.source_kind));
            }
            assert!(case.answerable || !case.forbidden_claims.is_empty());
        }
    }
    let faults: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/v0223_retrieval/faults.json"))?;
    assert_eq!(faults["cases"].as_array().unwrap().len(), 40);
    assert!(faults["cases"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f["execution_status"] == "planned"));
    assert_eq!(
        manifest["review_status"],
        "awaiting_independent_human_review"
    );
    Ok(())
}

#[tokio::test]
async fn capture_real_lexical_baseline() -> anyhow::Result<()> {
    use std::time::Instant;
    use time::{Duration, OffsetDateTime};
    use zen_agent_adapters::{
        filesystem_knowledge_capabilities, FilesystemKnowledgeRetriever, SqliteRuntimeStateStore,
    };
    use zen_agent_app::{
        execute_recall_fusion, finalize_recall_selection, normalize_and_gate_recall_candidates,
        RecallScoreNormalizer,
    };
    use zen_agent_domain::*;
    use zen_agent_ports::{KnowledgeRetrieverPort, MemoryStorePort};
    let temp = tempfile::tempdir()?;
    let corpus: EvalCorpus =
        serde_json::from_str(include_str!("fixtures/v0223_retrieval/holdout.json"))?;
    let store = SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        temp.path().join("memory.sqlite").display()
    ))
    .await?;
    let mut names = std::collections::HashMap::new();
    let docs = temp.path().join("docs");
    std::fs::create_dir(&docs)?;
    for (index, doc) in corpus.documents.iter().enumerate() {
        if doc.source_kind == "memory" {
            let mut record = MemoryRecord::new_workspace(
                "eval".into(),
                doc.title.clone(),
                doc.content.clone(),
                OffsetDateTime::UNIX_EPOCH,
            );
            record.memory_id = MemoryId(uuid::Uuid::from_u128(index as u128 + 1));
            names.insert(record.memory_id.clone(), doc.id.clone());
            store.create_memory(record).await?;
        } else if doc.source_kind == "file" {
            std::fs::write(
                docs.join(format!("{}.md", doc.id)),
                // Excerpts reject control characters. Materialize bilingual
                // paragraphs as separate chunks, retaining the same source ID.
                format!("# {}\n\n{}", doc.title, doc.content.replace('\n', "\n\n")),
            )?;
        }
    }
    let backend = KnowledgeBackendId::new("eval-files")?;
    let descriptor = KnowledgeBackendDescriptor::new(
        backend.clone(),
        KnowledgeTitle::new("Evaluation fixtures")?,
        KnowledgeAdapterKind::new("filesystem")?,
        KnowledgeBackendPolicy {
            enabled: true,
            required: false,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Disabled,
        },
        KnowledgeBackendLocation::FilesystemRoot(docs),
        KnowledgeBackendSourceScope::Workspace,
        vec![],
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        filesystem_knowledge_capabilities(),
    )?;
    let files = FilesystemKnowledgeRetriever::new(descriptor, temp.path().to_path_buf())?;
    let policy = RecallScoringPolicyV1::release_default();
    let normalizer = RecallScoreNormalizer::new(policy.clone())?;
    let mut results = Vec::new();
    for case in &corpus.cases {
        let started = Instant::now();
        let mut backend_diagnostics = None;
        let ids = if case.source_kind == "memory" {
            let query = MemoryRecallQuery {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                workspace_id: "eval".into(),
                session_id: None,
                scopes: vec![MemoryScope::Workspace],
                external_scope: None,
                prompt: case.query.clone(),
                limit: 5,
                char_budget: 16_384,
                min_score: Some(1),
                now: OffsetDateTime::UNIX_EPOCH,
            };
            let fusion = execute_recall_fusion(
                &store,
                None,
                query.clone(),
                false,
                &local_vector_query_context(),
            )
            .await;
            let gate = normalize_and_gate_recall_candidates(&normalizer, &query, fusion.candidates);
            let selection = finalize_recall_selection(
                gate.admitted,
                &Default::default(),
                &policy,
                RecallSelectionPolicy {
                    top_k: 5,
                    char_budget: 16_384,
                },
            );
            selection
                .selected
                .iter()
                .map(|hit| names[&hit.identity.0].clone())
                .collect::<Vec<_>>()
        } else if case.source_kind == "file" {
            let query = KnowledgeQuery::new(
                KnowledgeRequestScope::from_trusted_context(
                    WorkspaceId("eval".into()),
                    temp.path().to_path_buf(),
                    None,
                    KnowledgeRequestOrigin::Operator,
                    [backend.clone()],
                )?,
                KnowledgeQueryText::new(case.query.clone())?,
                vec![backend.clone()],
                vec![],
                KnowledgeMetadata::empty(),
                5,
                16_384,
                OffsetDateTime::now_utc() + Duration::seconds(10),
            )?;
            let response = files.search(query).await?;
            backend_diagnostics = Some(serde_json::to_value(&response.diagnostics)?);
            assert_ne!(
                response.diagnostics.state,
                KnowledgeSearchState::Timeout,
                "file fixture timed out"
            );
            assert_ne!(
                response.diagnostics.state,
                KnowledgeSearchState::Degraded,
                "file fixture unreadable: {:?}",
                response.diagnostics
            );
            response
                .hits
                .iter()
                .map(|hit| {
                    hit.metadata.as_map()["relative_path"]
                        .trim_end_matches(".md")
                        .to_owned()
                })
                .collect()
        } else {
            Vec::new()
        };
        let supported = case.source_kind != "history";
        let metrics = supported.then(|| rank_metrics(&ids, &case.relevance, 5));
        results.push(
            serde_json::json!({"schema_revision":1,"mode":"lexical","case_id":case.case_id,
            "source_kind":case.source_kind,"language":case.language,"answerable":case.answerable,
            "synonym":case.synonym,"critical_exact":case.critical_exact,"ranked_ids":ids,
            "elapsed_us":started.elapsed().as_micros(),"metrics":metrics,
            "backend_diagnostics":backend_diagnostics,
            "lexical_revision":RETRIEVAL_LEXICAL_REVISION,
            "query_revision":if case.source_kind == "file" { RETRIEVAL_QUERY_REVISION } else { 0 },
            "outcome":if supported {"measured"} else {"history_not_implemented"},
            "native_score_revision":policy.channel_score_revision}),
        );
    }
    assert_eq!(results.len(), 240);
    assert_eq!(
        results
            .iter()
            .filter(|r| r["outcome"] == "measured")
            .count(),
        160
    );
    if let Some(path) = std::env::var_os("ZEN_V0223_EVAL_OUTPUT") {
        let mut groups = BTreeMap::<String, Vec<&serde_json::Value>>::new();
        for row in results.iter().filter(|r| r["outcome"] == "measured") {
            let kind = row["source_kind"].as_str().unwrap();
            let language = row["language"].as_str().unwrap();
            for group in [
                format!("{kind}/all"),
                format!("{kind}/{language}"),
                format!(
                    "{kind}/{}",
                    if row["answerable"] == true {
                        "answerable"
                    } else {
                        "unanswerable"
                    }
                ),
            ] {
                groups.entry(group).or_default().push(row);
            }
            for tag in ["synonym", "critical_exact"] {
                if row[tag] == true {
                    groups.entry(format!("{kind}/{tag}")).or_default().push(row);
                }
            }
        }
        let aggregates: BTreeMap<_, _> = groups
            .into_iter()
            .map(|(group, rows)| {
                let n = rows.len() as f64;
                let hit_count = rows
                    .iter()
                    .filter(|r| r["metrics"]["hit_at_k"] == true)
                    .count();
                let ndcg = rows
                    .iter()
                    .map(|r| r["metrics"]["ndcg_at_k"].as_f64().unwrap())
                    .sum::<f64>()
                    / n;
                let empty_count = rows
                    .iter()
                    .filter(|r| r["ranked_ids"].as_array().unwrap().is_empty())
                    .count();
                (
                    group,
                    serde_json::json!({"count":rows.len(),"hit_count":hit_count,
                "hit_at_5":hit_count as f64/n,"mean_ndcg_at_5":ndcg,"empty_count":empty_count}),
                )
            })
            .collect();
        std::fs::create_dir_all(&path)?;
        let output = std::path::PathBuf::from(path);
        let raw = results
            .iter()
            .map(|r| serde_json::to_string(r).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        std::fs::write(output.join("results.jsonl"), raw)?;
        std::fs::write(
            output.join("summary.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
            "schema_revision":1,"corpus_revision":1,"mode":"lexical","measured_cases":160,
            "history_unavailable_cases":80,"seed":0,"native_score_revision":policy.channel_score_revision,
            "lexical_revision":RETRIEVAL_LEXICAL_REVISION,"aggregates":aggregates,
            "filesystem_query_revision":RETRIEVAL_QUERY_REVISION,"memory_query_revision":0,
            "policy_digest":policy.digest()?,"human_quality_review":"pending",
            "source_provenance":"authored_synthetic_fixture","cases":results}))?,
        )?;
    }
    Ok(())
}

// This fixture uses the explicit local transport and its original policy.
fn local_vector_query_context() -> zen_agent_domain::MemoryVectorQueryContext {
    zen_agent_domain::MemoryVectorQueryContext {
        policy: Default::default(),
        remote: false,
        provider_boundary_ref: None,
    }
}
