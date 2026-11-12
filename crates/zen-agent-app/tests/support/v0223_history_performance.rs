use anyhow::{ensure, Result};
use std::time::Instant;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{HistoryStorePort, SessionStorePort};

#[tokio::test]
async fn history_100k_performance_20_warmup_100_measurements() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("history-performance.sqlite");
    let url = format!("sqlite://{}", path.display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let session = SessionId(Uuid::from_u128(1));
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session.clone(),
            workspace_id: "perf".into(),
            authorization_root: dir.path().into(),
            working_directory: dir.path().into(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    let seed = Instant::now();
    sqlx::query("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<100000) INSERT INTO runtime_events(event_id,session_id,sequence_no,event_kind,payload_json,recorded_at) SELECT printf('%08x-0000-4000-8000-%012x',x,x),?1,x,'UserPromptSubmitted',json_object('prompt_text',CASE WHEN x=100000 THEN '末尾证据 source_digest 核对指纹' ELSE printf('garden record %d',x) END),'2026-10-29T00:00:00Z' FROM n")
        .bind(session.0.to_string()).execute(&raw).await?;
    let seed_ms = seed.elapsed().as_millis();
    let rebuild = Instant::now();
    let mut scanned = 0;
    loop {
        let page = store.project_page(100).await?;
        scanned += page.scanned;
        if !page.has_more {
            break;
        }
        ensure!(scanned <= 100000, "unexpected projection loop");
    }
    ensure!(
        scanned == 100000 && store.index_ready().await?,
        "100k projection incomplete"
    );
    let rebuild_ms = rebuild.elapsed().as_millis();
    let scope = HistoryAccessScope {
        owner: RetrievalOwner {
            user_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            workspace_id: "perf".into(),
            session_id: session.clone(),
            task_id: "perf".into(),
            turn_id: "perf".into(),
            authorization_digest: "temporary-performance-fixture".into(),
        },
        allowed_session_ids: vec![session],
    };
    let mut measurements = Vec::new();
    for text in [
        "末尾证据",
        "source_digest",
        "指纹 source_digest",
        "为什么需要核对末尾证据？",
    ] {
        let query: HistorySearch =
            serde_json::from_value(serde_json::json!({"query":text,"limit":5}))?;
        let first = Instant::now();
        let page = store.search(&scope, &query).await?;
        let first_query_us = first.elapsed().as_micros();
        ensure!(
            page.hits.len() == 1 && page.complete,
            "last source must be searchable"
        );
        for _ in 0..20 {
            store.search(&scope, &query).await?;
        }
        let mut times = Vec::new();
        for _ in 0..100 {
            let started = Instant::now();
            let page = store.search(&scope, &query).await?;
            times.push(started.elapsed().as_micros() as u64);
            ensure!(
                page.hits.len() == 1 && page.complete,
                "incomplete performance result"
            );
        }
        let mut sorted = times.clone();
        sorted.sort_unstable();
        measurements.push(serde_json::json!({"query":text,"warmup":20,"samples":100,"elapsed_us":times,"p50_ms":sorted[49] as f64/1000.,"p95_ms":sorted[94] as f64/1000.,"first_query_us":first_query_us}));
    }
    let out = std::path::PathBuf::from(std::env::var("ZEN_V0223_HISTORY_EVAL_OUTPUT")?);
    std::fs::create_dir_all(&out)?;
    std::fs::write(
        out.join("history-performance.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "stage":"actual_sqlite_store_search","events":100000,"indexed":scanned,"seed_ms":seed_ms,"rebuild_ms":rebuild_ms,
        "database_bytes_including_wal_shm":super::semantic_live::database_size(&path),"peak_rss_bytes":super::semantic_live::peak_rss(),"measurements":measurements,
            "materialization_contract":{"candidate_metadata_limit":200,"store_authoritative_body_budget_bytes":HISTORY_SOURCE_PAGE_BYTES/2,"whole_corpus_body_scan":false,"basis":"history_search.rs selects bounded ID/digest metadata via FTS then verified_source enforces a per-page byte budget; this is a code-bound contract, not a measured I/O counter"}
        }))?,
    )?;
    raw.close().await;
    ensure!(
        measurements
            .iter()
            .all(|m| m["p95_ms"].as_f64().is_some_and(|p| p <= 300.0)),
        "history 100k warm p95 exceeds 300ms"
    );
    Ok(())
}
