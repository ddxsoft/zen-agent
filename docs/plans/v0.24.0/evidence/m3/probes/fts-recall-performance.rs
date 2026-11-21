//! Copy into crates/zen-agent-adapters/tests/m3_t2_fts_perf.rs and run with
//! LIBSQLITE3_FLAGS=-DSQLITE_ENABLE_STMT_SCANSTATUS. See the T2 evidence report.

use anyhow::{ensure, Result};
use std::{
    collections::HashSet,
    ffi::{c_char, c_int, c_uint, c_void, CStr},
    ptr,
    sync::Mutex,
    time::Instant,
};
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    retrieval_terms, MemoryRecallAdapterPath, MemoryRecallQuery, MemoryRecord, MemoryScope,
    RecallChannelDegradedReason, RecallChannelRequest, UserId,
};
use zen_agent_ports::MemoryStorePort;

const TRACE_STMT: c_uint = 1;
const TRACE_PROFILE: c_uint = 2;
const SCANSTAT_NVISIT: c_int = 1;
const SCANSTAT_EXPLAIN: c_int = 4;
type Trace = unsafe extern "C" fn(c_uint, *mut c_void, *mut c_void, *mut c_void) -> c_int;
type AutoExtension = unsafe extern "C" fn(*mut c_void, *mut *mut c_char, *const c_void) -> c_int;

// SQLx already links bundled SQLite. The temporary probe uses its public C ABI.
unsafe extern "C" {
    fn sqlite3_auto_extension(callback: Option<AutoExtension>) -> c_int;
    fn sqlite3_trace_v2(
        connection: *mut c_void,
        mask: c_uint,
        callback: Option<Trace>,
        context: *mut c_void,
    ) -> c_int;
    fn sqlite3_stmt_scanstatus_v2(
        stmt: *mut c_void,
        index: c_int,
        op: c_int,
        flags: c_int,
        value: *mut c_void,
    ) -> c_int;
    fn sqlite3_stmt_scanstatus_reset(stmt: *mut c_void);
    fn sqlite3_libversion() -> *const c_char;
}

#[derive(Default)]
struct Counts {
    statements: u64,
    scans: u64,
    scan_rows: u64,
    readiness_scans: u64,
    readiness_rows: u64,
    active: HashSet<usize>,
}

static SAMPLE: Mutex<Option<Counts>> = Mutex::new(None);

unsafe extern "C" fn install(
    connection: *mut c_void,
    _: *mut *mut c_char,
    _: *const c_void,
) -> c_int {
    // SQLite supplies a live handle and owns the callback lifetime.
    unsafe {
        sqlite3_trace_v2(
            connection,
            TRACE_STMT | TRACE_PROFILE,
            Some(trace),
            ptr::null_mut(),
        )
    }
}

unsafe extern "C" fn trace(
    event: c_uint,
    _: *mut c_void,
    stmt: *mut c_void,
    detail: *mut c_void,
) -> c_int {
    let mut sample = SAMPLE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(counts) = sample.as_mut() else {
        return 0;
    };
    let address = stmt as usize;
    // SQLite emits comment-prefixed STMT events for triggers and internal FTS statements.
    // Count submitted SQL statements and their scan loops, excluding those internal events.
    unsafe {
        if event == TRACE_STMT && !CStr::from_ptr(detail.cast()).to_bytes().starts_with(b"--") {
            counts.active.insert(address);
            sqlite3_stmt_scanstatus_reset(stmt);
        } else if event == TRACE_PROFILE && counts.active.remove(&address) {
            counts.statements += 1;
            let mut index = 0;
            loop {
                let mut explanation: *const c_char = ptr::null();
                if sqlite3_stmt_scanstatus_v2(
                    stmt,
                    index,
                    SCANSTAT_EXPLAIN,
                    0,
                    (&mut explanation as *mut *const c_char).cast(),
                ) != 0
                {
                    break;
                }
                let mut visits: i64 = 0;
                sqlite3_stmt_scanstatus_v2(
                    stmt,
                    index,
                    SCANSTAT_NVISIT,
                    0,
                    (&mut visits as *mut i64).cast(),
                );
                let plan = CStr::from_ptr(explanation).to_bytes();
                if visits > 0 && plan.starts_with(b"SCAN ") {
                    counts.scans += 1;
                    counts.scan_rows += visits as u64;
                    if plan.starts_with(b"SCAN f VIRTUAL TABLE INDEX 0:") {
                        counts.readiness_scans += 1;
                        counts.readiness_rows += visits as u64;
                    }
                }
                index += 1;
            }
        }
    }
    0
}

const NEEDLE: &str = "target_alpha_needle";

fn query(text: &str) -> MemoryRecallQuery {
    MemoryRecallQuery {
        owner_id: UserId::local_single_user(),
        workspace_id: "eval".into(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        prompt: text.into(),
        limit: 5,
        char_budget: 4096,
        min_score: Some(1),
        now: OffsetDateTime::UNIX_EPOCH,
    }
}

async fn seed(url: &str, size: usize) -> Result<(sqlx::SqlitePool, bool)> {
    drop(SqliteRuntimeStateStore::connect(url).await?);
    let pool = sqlx::SqlitePool::connect(url).await?;
    let mut tx = pool.begin().await?;
    // The historical baseline requires its legacy fallback index.
    let has_legacy: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'memory_fts')")
            .fetch_one(&mut *tx)
            .await?;
    let owner = UserId::local_single_user().0.to_string();
    for index in 0..size {
        let id = uuid::Uuid::from_u128(index as u128 + 1).to_string();
        let title = if index == size / 2 {
            NEEDLE.to_owned()
        } else {
            format!("doc_title_{index}")
        };
        let body = format!("background filler record {index} for lexical scan benchmark");
        sqlx::query(
            "INSERT INTO memories(memory_id, workspace_id, scope, title, content, created_at, updated_at, owner_id)
             VALUES(?1, 'eval', 'WORKSPACE', ?2, ?3, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', ?4)",
        )
        .bind(&id)
        .bind(&title)
        .bind(&body)
        .bind(&owner)
        .execute(&mut *tx)
        .await?;
        if has_legacy {
            sqlx::query("INSERT INTO memory_fts(memory_id, title, content) VALUES(?1, ?2, ?3)")
                .bind(&id)
                .bind(&title)
                .bind(&body)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("INSERT INTO memory_fts_v2(memory_id, title, content) VALUES(?1, ?2, ?3)")
            .bind(&id)
            .bind(retrieval_terms(&title).join(" "))
            .bind(retrieval_terms(&body).join(" "))
            .execute(&mut *tx)
            .await?;
    }
    if has_legacy {
        sqlx::query("UPDATE memory_fts_metadata SET covered_memory_count = ?1 WHERE singleton = 1")
            .bind(size as i64)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok((pool, has_legacy))
}

async fn recall(store: &SqliteRuntimeStateStore, text: &str, diagnostics: bool) -> Result<()> {
    if diagnostics {
        let result = store
            .recall_memories_for_context_with_diagnostics(query(text))
            .await?;
        ensure!(result
            .results
            .iter()
            .any(|entry| entry.record.title == text));
    } else {
        let batch = store
            .load_fts_recall_channel(RecallChannelRequest::for_query(query(text)))
            .await?;
        ensure!(batch.hits.len() == 1);
    }
    Ok(())
}

async fn measure(
    size: usize,
    name: &str,
    runs: usize,
    mut operation: impl AsyncFnMut(usize) -> Result<()>,
) -> Result<()> {
    let mut millis = Vec::with_capacity(runs);
    *SAMPLE.lock().unwrap() = Some(Counts::default());
    for index in 0..runs {
        let started = Instant::now();
        operation(index).await?;
        millis.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    let counts = SAMPLE.lock().unwrap().take().unwrap();
    ensure!(
        counts.statements >= runs as u64,
        "missing SQLite trace events"
    );
    ensure!(counts.active.is_empty(), "unpaired SQLite trace events");
    millis.sort_by(f64::total_cmp);
    let quantile = |percent: usize| millis[(percent * runs).div_ceil(100) - 1];
    println!(
        "{size} | {name} | {runs} | {} | {} | {} | {} | {} | {:.3} | {:.3}",
        counts.statements,
        counts.scans,
        counts.scan_rows,
        counts.readiness_scans,
        counts.readiness_rows,
        quantile(50),
        quantile(95),
    );
    Ok(())
}

#[tokio::test]
async fn m3_t2_fts_performance() -> Result<()> {
    // Set before opening any SQLite connection in this dedicated test executable.
    ensure!(unsafe { sqlite3_auto_extension(Some(install)) } == 0);
    println!(
        "SQLite {}",
        unsafe { CStr::from_ptr(sqlite3_libversion()) }.to_string_lossy()
    );
    println!("size | scenario | runs | SQL | scan loops | scan rows | readiness loops | readiness rows | p50 ms | p95 ms");
    for size in [1_000, 10_000] {
        let work = tempfile::tempdir()?;
        let url = format!("sqlite://{}", work.path().join("fts.sqlite").display());
        let (external, has_legacy) = seed(&url, size).await?;
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        for diagnostics in [false, true] {
            for _ in 0..3 {
                recall(&store, NEEDLE, diagnostics).await?;
            }
            let scenario = if diagnostics { "diagnostics" } else { "raw" };
            measure(size, scenario, 20, async |_| {
                recall(&store, NEEDLE, diagnostics).await
            })
            .await?;
        }

        measure(size, "write+raw", 5, async |index| {
            let title = format!("controlled_token_{index}");
            store
                .create_memory(MemoryRecord::new_workspace(
                    "eval".into(),
                    title.clone(),
                    "body".into(),
                    OffsetDateTime::UNIX_EPOCH,
                ))
                .await?;
            recall(&store, &title, false).await
        })
        .await?;

        for diagnostics in [false, true] {
            recall(&store, NEEDLE, diagnostics).await?;
            sqlx::query("INSERT INTO memory_fts_v2(memory_id,title,content) VALUES('ext-orphan','orphan','orphan')")
                .execute(&external)
                .await?;
            let scenario = if diagnostics {
                "external+diagnostics"
            } else {
                "external+raw"
            };
            measure(size, scenario, 1, async |_| {
                if has_legacy {
                    return recall(&store, NEEDLE, diagnostics).await;
                }
                if diagnostics {
                    let outcome = store
                        .recall_memories_for_context_with_diagnostics(query(NEEDLE))
                        .await?;
                    ensure!(
                        outcome.diagnostics.adapter_path
                            == MemoryRecallAdapterPath::KeywordFallback
                    );
                    ensure!(outcome
                        .results
                        .iter()
                        .any(|entry| entry.record.title == NEEDLE));
                } else {
                    let batch = store
                        .load_fts_recall_channel(RecallChannelRequest::for_query(query(NEEDLE)))
                        .await?;
                    ensure!(batch.hits.is_empty());
                    ensure!(
                        batch.degraded_reason
                            == Some(RecallChannelDegradedReason::FtsIndexNotReady)
                    );
                }
                Ok(())
            })
            .await?;
            sqlx::query("DELETE FROM memory_fts_v2 WHERE memory_id = 'ext-orphan'")
                .execute(&external)
                .await?;
        }
        external.close().await;
    }
    Ok(())
}
