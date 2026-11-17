// Observational M0 probe: actual public SQLite adapter, synthetic file databases.
// Compiled against the exact rlibs produced by the recorded Cargo test build.
use anyhow::{ensure, Result};
use serde_json::{json, Map, Value};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex};
use std::time::Instant;
use tracing::{field::{Field, Visit}, Event, Subscriber};
use tracing_subscriber::{layer::Context, prelude::*, Layer};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{MemoryRecallQuery, MemoryScope, RecallChannelRequest, UserId};
use zen_agent_ports::MemoryStorePort;

#[derive(Clone, Default)]
struct Observer {
    active: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<Value>>>,
}
struct Fields(Map<String, Value>);
impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), json!(format!("{value:?}")));
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().into(), json!(value));
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.0.insert(field.name().into(), json!(value));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), json!(value));
    }
}
impl<S: Subscriber> Layer<S> for Observer {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() == "sqlx::query" && self.active.load(Ordering::Relaxed) {
            let mut fields = Fields(Map::new());
            event.record(&mut fields);
            self.events.lock().unwrap().push(Value::Object(fields.0));
        }
    }
}
async fn operation(store: &SqliteRuntimeStateStore, query: &MemoryRecallQuery, mode: &str, expected: &str) -> Result<()> {
    match mode {
        "lexical_revision" => ensure!(store.memory_lexical_revision().await? == 2, "v2 must be ready"),
        "fts_channel" => {
            let batch = store.load_fts_recall_channel(RecallChannelRequest::for_query(query.clone())).await?;
            ensure!(batch.hits.len() == 1 && batch.hits[0].identity.0.0.to_string() == expected, "channel must return only the authorized P314 fixture");
            ensure!(batch.degraded_reason.is_none(), "unexpected channel degradation");
        }
        "store_context_recall" => {
            let hits = store.recall_memories_for_context(query.clone()).await?;
            ensure!(hits.len() == 1 && hits[0].record.memory_id.0.to_string() == expected, "context recall must return only the authorized P314 fixture");
            ensure!(hits[0].record.content.contains("P314") && hits[0].degraded_reason.is_none(), "body/quality assertion failed");
        }
        _ => anyhow::bail!("unknown probe mode"),
    }
    Ok(())
}
async fn run(observer: Observer) -> Result<()> {
    let mut results = Vec::new();
    for count in [1000_i64, 10000, 100000] {
        let dir = tempfile::tempdir()?;
        let url = format!("sqlite://{}", dir.path().join("synthetic.sqlite").to_string_lossy().replace('\\', "/"));
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        let raw = sqlx::SqlitePool::connect(&url).await?;
        let sqlite: String = sqlx::query_scalar("SELECT sqlite_version()").fetch_one(&raw).await?;
        let mut tx = raw.begin().await?;
        sqlx::query("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<?1) INSERT INTO memories(memory_id,workspace_id,scope,session_id,source_task_id,title,content,created_at,updated_at,owner_id) SELECT printf('%08x-0000-4000-8000-%012x',x,x),CASE WHEN x=2 THEN 'other-workspace' ELSE 'm0-synthetic' END,'WORKSPACE',NULL,NULL,'synthetic title',CASE WHEN x IN(1,2,?1) THEN 'needle P314 synthetic evidence' ELSE 'garden synthetic body' END,'2026-11-17T00:00:00Z','2026-11-17T00:00:00Z',CASE WHEN x=1 THEN '11111111-1111-4111-8111-111111111111' ELSE '00000000-0000-0000-0000-000000000000' END FROM n")
            .bind(count).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO memory_fts_v2(memory_id,title,content) SELECT memory_id,title,content FROM memories").execute(&mut *tx).await?;
        tx.commit().await?;
        let query = MemoryRecallQuery {
            owner_id: UserId::local_single_user(), workspace_id: "m0-synthetic".into(), session_id: None,
            scopes: vec![MemoryScope::Workspace], prompt: "needle".into(), limit: 5, char_budget: 8192,
            min_score: Some(1), now: time::OffsetDateTime::UNIX_EPOCH,
        };
        let expected = format!("{:08x}-0000-4000-8000-{:012x}", count, count);
        for mode in ["lexical_revision", "fts_channel", "store_context_recall"] {
            for _ in 0..20 { operation(&store, &query, mode, &expected).await?; }
            let mut samples = Vec::new();
            let mut statement_counts = Vec::new();
            let mut returned_rows = Vec::new();
            let mut first_trace = Vec::new();
            for sample in 0..100 {
                observer.events.lock().unwrap().clear();
                observer.active.store(true, Ordering::Relaxed);
                let start = Instant::now();
                let outcome = operation(&store, &query, mode, &expected).await;
                let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                observer.active.store(false, Ordering::Relaxed);
                outcome?;
                let events = observer.events.lock().unwrap().clone();
                ensure!(!events.is_empty(), "SQLx query tracing must be observed; zero is not a valid statement count");
                statement_counts.push(events.len());
                returned_rows.push(events.iter().filter_map(|e| e["rows_returned"].as_u64()).sum::<u64>());
                if sample == 0 { first_trace = events; }
                samples.push(elapsed_ms);
            }
            let mut sorted = samples.clone();
            sorted.sort_by(f64::total_cmp);
            results.push(json!({"mode":mode,"rows":count,"sqlite":sqlite,"warmup":20,"samples_ms":samples,"p50_ms":sorted[49],"p95_ms":sorted[94],"sqlx_completed_queries_per_sample":statement_counts,"sqlx_returned_rows_per_sample":returned_rows,"first_sample_query_events":first_trace,"quality":"one authorized P314 fixture; matching rows for another owner/workspace excluded; local fixture only"}));
        }
        raw.close().await;
        drop(store);
    }
    println!("{}", serde_json::to_string_pretty(&json!({"evidence_level":"actual public SQLite adapter on synthetic file DB; tracing observer overhead included; no model/service HTTP/gRPC, Team authorization binding or heap proof","statement_count_definition":"SQLx top-level completed-query events; excludes implicit SQLite/FTS trigger internals; returned rows are not scanned rows","results":results}))?);
    Ok(())
}
fn main() -> Result<()> {
    let observer = Observer::default();
    tracing_subscriber::registry().with(observer.clone()).init();
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(run(observer))
}
