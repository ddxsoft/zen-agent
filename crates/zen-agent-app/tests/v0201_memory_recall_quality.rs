use anyhow::Result;
use serde::Deserialize;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    execute_recall_fusion, finalize_recall_selection, normalize_and_gate_recall_candidates,
    RecallScoreNormalizer,
};
use zen_agent_domain::{
    MemoryRecallQuery, MemoryRecord, MemoryScope, RecallScoringPolicyV1, RecallSelectionPolicy,
};
use zen_agent_ports::MemoryStorePort;

#[derive(Deserialize)]
struct Corpus {
    cases: Vec<Case>,
}
#[derive(Deserialize)]
struct Case {
    id: String,
    workspace_id: String,
    query: String,
    top_k: usize,
    char_budget: usize,
    memories: Vec<Fact>,
    expected_ids: Vec<String>,
    critical_exact_fact: bool,
}
#[derive(Deserialize)]
struct Fact {
    id: String,
    scope: String,
    workspace_id: String,
    title: String,
    content: String,
}

#[tokio::test]
async fn real_sqlite_labeled_corpus() -> Result<()> {
    let corpus: Corpus =
        serde_json::from_str(include_str!("fixtures/v0201_memory_recall_corpus.json"))?;
    assert!(corpus.cases.len() >= 24);
    let policy = RecallScoringPolicyV1::release_default();
    let normalizer = RecallScoreNormalizer::new(policy.clone())?;
    let mut results = Vec::new();
    for case in corpus.cases {
        let path = std::env::temp_dir().join(format!("zen-v0201-corpus-{}.sqlite", Uuid::new_v4()));
        let store =
            SqliteRuntimeStateStore::connect(&format!("sqlite://{}", path.display())).await?;
        let mut names = std::collections::HashMap::new();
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
            record.memory_id = zen_agent_domain::MemoryId(Uuid::from_u128(names.len() as u128 + 1));
            names.insert(record.memory_id.clone(), fact.id);
            store.create_memory(record).await?;
        }
        let query = MemoryRecallQuery {
            workspace_id: case.workspace_id,
            session_id: None,
            scopes: vec![MemoryScope::User, MemoryScope::Workspace],
            prompt: case.query,
            limit: case.top_k,
            char_budget: case.char_budget,
            min_score: Some(1),
            now: OffsetDateTime::UNIX_EPOCH,
        };
        let fusion = execute_recall_fusion(&store, None, query.clone(), false).await;
        let gate = normalize_and_gate_recall_candidates(&normalizer, &query, fusion.candidates);
        let selection = finalize_recall_selection(
            gate.admitted,
            &Default::default(),
            &policy,
            RecallSelectionPolicy {
                top_k: case.top_k,
                char_budget: case.char_budget,
            },
        );
        let selected = selection
            .selected
            .iter()
            .map(|c| names[&c.identity.0].clone())
            .collect::<Vec<_>>();
        let hits = case
            .expected_ids
            .iter()
            .filter(|id| selected.contains(id))
            .count();
        let correct = if case.expected_ids.is_empty() {
            selected.is_empty()
        } else {
            hits == case.expected_ids.len()
        };
        if std::env::var_os("ZEN_MEMORY_FREEZE_BASELINE").is_none() {
            assert!(
                correct,
                "case {} selected {:?}, expected {:?}",
                case.id, selected, case.expected_ids
            );
        }
        results.push(serde_json::json!({"id":case.id,"selected":selected,"expected":case.expected_ids,"correct":correct,"critical":case.critical_exact_fact,"raw_hits":fusion.report.raw_hit_count}));
        drop(store);
        let _ = std::fs::remove_file(&path);
    }
    let evidence = serde_json::json!({"policy_digest":policy.digest()?,"scoring_revision":policy.scoring_revision,"native_revision":policy.channel_score_revision,"cases":results});
    if let Some(path) = std::env::var_os("ZEN_MEMORY_FREEZE_BASELINE") {
        std::fs::write(path, serde_json::to_string_pretty(&evidence)?)?;
    }
    println!("{}", serde_json::to_string(&evidence)?);
    Ok(())
}
