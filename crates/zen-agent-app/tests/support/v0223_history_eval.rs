use super::support::{rank_metrics, EvalCorpus};
use anyhow::Result;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{HistoryStorePort, RuntimeEventStorePort, SessionStorePort};

#[tokio::test]
async fn history_frozen_holdout_80_actual_sqlite_search() -> Result<()> {
    let frozen = include_bytes!("../fixtures/v0223_retrieval/holdout.json");
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/v0223_retrieval/manifest.json"))?;
    assert_eq!(
        manifest["sha256"]["holdout.json"],
        format!("{:x}", Sha256::digest(frozen))
    );
    let corpus: EvalCorpus = serde_json::from_slice(frozen)?;
    let dir = tempfile::tempdir()?;
    let store = SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        dir.path().join("history.sqlite").display()
    ))
    .await?;
    let session = SessionId(Uuid::from_u128(1));
    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000)?;
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session.clone(),
            workspace_id: "eval-history".into(),
            authorization_root: dir.path().into(),
            working_directory: dir.path().into(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let mut ids = std::collections::HashMap::new();
    for (index, doc) in corpus
        .documents
        .iter()
        .filter(|d| d.source_kind == "history")
        .enumerate()
    {
        // Stable ties are part of this retrieval-only evaluation. Fixture IDs
        // identify events but are never injected into searchable message text.
        let digest = Sha256::digest(doc.id.as_bytes());
        let id = RuntimeEventId(Uuid::from_bytes(digest[..16].try_into()?));
        ids.insert(id.clone(), doc.id.clone());
        let (kind, payload) = if index % 2 == 0 {
            (
                RuntimeEventKind::UserPromptSubmitted,
                serde_json::json!({"prompt_text":doc.content}),
            )
        } else {
            (
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::json!({"assistant_text":doc.content}),
            )
        };
        store
            .append_event(RuntimeEventRecord {
                event_id: id,
                session_id: session.clone(),
                sequence_no: 0,
                event_kind: kind,
                payload_json: payload.to_string(),
                recorded_at: now,
            })
            .await?;
    }
    while store.project_page(100).await?.has_more {}
    let scope = HistoryAccessScope {
        owner: RetrievalOwner {
            user_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            workspace_id: "eval-history".into(),
            session_id: session.clone(),
            task_id: "eval".into(),
            turn_id: "eval".into(),
            authorization_digest: "component-eval".into(),
        },
        allowed_session_ids: vec![session],
    };
    let mut results = Vec::new();
    let mut hit = 0;
    let mut ndcg = 0.0;
    let mut no_answer_nonempty = 0;
    let mut critical_misses = Vec::new();
    for case in corpus.cases.iter().filter(|c| c.source_kind == "history") {
        let query: HistorySearch =
            serde_json::from_value(serde_json::json!({"query":case.query,"limit":5}))?;
        let started = std::time::Instant::now();
        let page = store.search(&scope, &query).await?;
        let elapsed_us = started.elapsed().as_micros();
        let ranked: Vec<_> = page
            .hits
            .iter()
            .map(|h| ids[&h.anchor.event_id].clone())
            .collect();
        let metrics = rank_metrics(&ranked, &case.relevance, 5);
        if case.answerable {
            hit += usize::from(metrics.hit_at_k);
            ndcg += metrics.ndcg_at_k;
        } else {
            no_answer_nonempty += usize::from(!ranked.is_empty());
        }
        if case.critical_exact && !metrics.hit_at_k {
            critical_misses.push(case.case_id.clone());
        }
        results.push(serde_json::json!({"case_id":case.case_id,"language":case.language,"answerable":case.answerable,
            "query":case.query,"ranked":ranked,"metrics":metrics,"elapsed_us":elapsed_us,"complete":page.complete,"incomplete_reason":page.incomplete_reason}));
    }
    assert_eq!(results.len(), 80);
    assert_eq!(
        corpus
            .cases
            .iter()
            .filter(|c| c.source_kind == "history" && c.answerable)
            .count(),
        60
    );
    let report = serde_json::json!({"stage":"sqlite_retrieval_only","cases":80,"answerable":60,"unanswerable":20,
        "answerable_hit_at_5":hit as f64/60.0,"answerable_ndcg_at_5":ndcg/60.0,
        "unanswerable_nonempty_results":no_answer_nonempty,"critical_exact_misses":critical_misses,
        "corpus_sha256":format!("{:x}",Sha256::digest(frozen)),"lexical_revision":RETRIEVAL_LEXICAL_REVISION,
        "query_revision":RETRIEVAL_QUERY_REVISION,
        "product_qualified":false,"model_answers_evaluated":false});
    let out = std::env::var_os("ZEN_V0223_HISTORY_EVAL_OUTPUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/v0223-eval/history-v1")
        });
    std::fs::create_dir_all(&out)?;
    std::fs::write(
        out.join("history80-summary.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    std::fs::write(
        out.join("history80-results.json"),
        serde_json::to_vec_pretty(&results)?,
    )?;
    println!("{report}");
    Ok(())
}
