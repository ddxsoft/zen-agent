//! Smoke coverage for the additive `program_runs_v1` ledger store and its
//! startup reconciliation of orphaned `STARTED` rows.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::Result;
use sqlx::SqlitePool;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ApprovalTtlPolicy, ProgramOutcome, ProgramRunLink, ProgramRunRecord, ProgramRunState,
    ProgramSubcommandClass, SecurityDigest,
};
use zen_agent_ports::{
    MarkProgramRunFinished, MarkProgramRunRunning, ProgramRunListFilter, ProgramRunStorePort,
};

/// Fenced database file name created by `connect_v0200_fenced`.
const FENCED_DATABASE_FILE: &str = "runtime-v0200.sqlite3";

fn ttl() -> Result<ApprovalTtlPolicy> {
    ApprovalTtlPolicy::new(600, 28_800, 86_400)
}

/// Opens the fenced runtime store on a fresh temporary database.
async fn open_store() -> Result<(tempfile::TempDir, PathBuf, SqliteRuntimeStateStore)> {
    let directory = tempfile::tempdir()?;
    let configured = directory.path().join("runtime-state");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?;
    Ok((directory, configured, store))
}

async fn raw_pool(configured: &std::path::Path) -> Result<SqlitePool> {
    let url = format!(
        "sqlite://{}",
        configured.join(FENCED_DATABASE_FILE).display()
    );
    Ok(SqlitePool::connect(&url).await?)
}

/// Inserts a `STARTED` row through raw SQL to model a ledger row left behind by
/// a previous process: it exists in the database but not in this process's
/// live-run registry.
async fn insert_leftover_started_row(
    configured: &std::path::Path,
    record: &ProgramRunRecord,
) -> Result<()> {
    let pool = raw_pool(configured).await?;
    let result = sqlx::query(
        "INSERT INTO program_runs_v1 (\
             run_id, workspace_id, session_id, task_id, program_id, registry_digest, \
             subcommand, classification, argv_json, argv_digest, intent_id, recovery_of, \
             state, outcome, exit_code, elapsed_ms, link_json, handle_id, artifact_refs_json, \
             started_at, finished_at\
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&record.run_id)
    .bind(&record.workspace_id)
    .bind(&record.session_id)
    .bind(&record.task_id)
    .bind(&record.program_id)
    .bind(record.registry_digest.as_str())
    .bind(&record.subcommand)
    .bind(record.classification.as_str())
    .bind(&record.argv_json)
    .bind(record.argv_digest.as_str())
    .bind(&record.intent_id)
    .bind(&record.recovery_of)
    .bind(record.state.as_str())
    .bind(record.outcome.map(ProgramOutcome::as_str))
    .bind(record.exit_code)
    .bind(record.elapsed_ms.map(i64::try_from).transpose()?)
    .bind(&record.link_json)
    .bind(&record.handle_id)
    .bind(&record.artifact_refs_json)
    .bind(&record.started_at)
    .bind(&record.finished_at)
    .execute(&pool)
    .await;
    pool.close().await;
    result?;
    Ok(())
}

fn test_digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64)))
        .expect("synthetic digest is well-formed")
}

fn link(last_observation: &str, last_recovery_run_id: Option<&str>) -> String {
    serde_json::to_string(&ProgramRunLink {
        schema_version: "animation.zen.link/v1".to_owned(),
        intent_id: "intent-1".to_owned(),
        zen_session_id: "session-1".to_owned(),
        workspace_ref: "ws-1".to_owned(),
        fields: BTreeMap::new(),
        last_observation: last_observation.to_owned(),
        next_read: None,
        unresolved_fields: Vec::new(),
        last_recovery_run_id: last_recovery_run_id.map(str::to_owned),
    })
    .expect("program run link serializes")
}

#[allow(clippy::too_many_arguments)]
fn run_record(
    run_id: &str,
    workspace_id: &str,
    session_id: &str,
    program_id: &str,
    intent_id: &str,
    classification: ProgramSubcommandClass,
    argv_digest: SecurityDigest,
    started_at: &str,
) -> ProgramRunRecord {
    ProgramRunRecord {
        run_id: run_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        session_id: session_id.to_owned(),
        task_id: format!("task-{run_id}"),
        program_id: program_id.to_owned(),
        registry_digest: test_digest('a'),
        subcommand: "shot generate".to_owned(),
        classification,
        argv_json: "[\"shot\",\"generate\"]".to_owned(),
        argv_digest,
        intent_id: intent_id.to_owned(),
        recovery_of: None,
        state: ProgramRunState::Started,
        outcome: None,
        exit_code: None,
        elapsed_ms: None,
        link_json: None,
        handle_id: None,
        artifact_refs_json: None,
        started_at: started_at.to_owned(),
        finished_at: None,
    }
}

async fn finish(
    store: &SqliteRuntimeStateStore,
    record: &ProgramRunRecord,
    outcome: ProgramOutcome,
    link_json: Option<String>,
    finished_at: &str,
) -> Result<()> {
    let updated = store
        .mark_finished(MarkProgramRunFinished {
            run_id: record.run_id.clone(),
            outcome,
            exit_code: None,
            elapsed_ms: 7,
            link_json,
            artifact_refs_json: None,
            finished_at: finished_at.to_owned(),
        })
        .await?;
    anyhow::ensure!(updated, "expected run {} to transition", record.run_id);
    Ok(())
}

fn by_run_id<'a>(records: &'a [ProgramRunRecord], run_id: &str) -> &'a ProgramRunRecord {
    records
        .iter()
        .find(|record| record.run_id == run_id)
        .unwrap_or_else(|| panic!("run {run_id} is missing from the ledger"))
}

// Scenario 1: insert_started -> mark_finished -> list_runs with scope/limit filters.
#[tokio::test]
async fn insert_mark_finished_and_list_runs_roundtrip_all_columns_and_filters() -> Result<()> {
    let (_directory, _configured, store) = open_store().await?;

    let mut record_a = run_record(
        "run-a",
        "ws-1",
        "session-1",
        "anim",
        "intent-a",
        ProgramSubcommandClass::Write,
        test_digest('b'),
        "2026-12-14T00:00:01Z",
    );
    record_a.recovery_of = Some("run-before-a".to_owned());
    record_a.link_json = Some(link("outcome_unknown", None));
    let record_b = run_record(
        "run-b",
        "ws-1",
        "session-1",
        "anim",
        "intent-b",
        ProgramSubcommandClass::Read,
        test_digest('c'),
        "2026-12-14T00:00:02Z",
    );
    let record_c = run_record(
        "run-c",
        "ws-2",
        "session-2",
        "other",
        "intent-a",
        ProgramSubcommandClass::Write,
        test_digest('d'),
        "2026-12-14T00:00:03Z",
    );
    store.insert_started(record_a.clone()).await?;
    store.insert_started(record_b.clone()).await?;
    store.insert_started(record_c.clone()).await?;

    // A fresh read must round-trip every one of the twenty-one DDL columns.
    let listed = store.list_runs(ProgramRunListFilter::default()).await?;
    assert_eq!(
        listed,
        vec![record_c.clone(), record_b.clone(), record_a.clone()],
        "list_runs must return all columns ordered by started_at DESC"
    );

    let finished_link = link("succeeded", None);
    assert!(
        store
            .mark_finished(MarkProgramRunFinished {
                run_id: record_a.run_id.clone(),
                outcome: ProgramOutcome::Succeeded,
                exit_code: Some(0),
                elapsed_ms: 1_234,
                link_json: Some(finished_link.clone()),
                artifact_refs_json: None,
                finished_at: "2026-12-14T00:00:04Z".to_owned(),
            })
            .await?
    );
    assert!(
        !store
            .mark_finished(MarkProgramRunFinished {
                run_id: record_a.run_id.clone(),
                outcome: ProgramOutcome::Failed,
                exit_code: Some(1),
                elapsed_ms: 1,
                link_json: None,
                artifact_refs_json: None,
                finished_at: "2026-12-14T00:00:05Z".to_owned(),
            })
            .await?,
        "a terminal transition must never be overwritten"
    );

    let mut expected_a = record_a.clone();
    expected_a.state = ProgramRunState::Finished;
    expected_a.outcome = Some(ProgramOutcome::Succeeded);
    expected_a.exit_code = Some(0);
    expected_a.elapsed_ms = Some(1_234);
    expected_a.link_json = Some(finished_link);
    expected_a.finished_at = Some("2026-12-14T00:00:04Z".to_owned());

    let scoped = store
        .list_runs(ProgramRunListFilter {
            workspace_id: Some("ws-1".to_owned()),
            intent_id: Some("intent-a".to_owned()),
            ..ProgramRunListFilter::default()
        })
        .await?;
    assert_eq!(scoped, vec![expected_a.clone()]);

    let workspace_only = store
        .list_runs(ProgramRunListFilter {
            workspace_id: Some("ws-1".to_owned()),
            ..ProgramRunListFilter::default()
        })
        .await?;
    assert_eq!(workspace_only, vec![record_b.clone(), expected_a.clone()]);

    let session_scope = store
        .list_runs(ProgramRunListFilter {
            session_id: Some("session-1".to_owned()),
            ..ProgramRunListFilter::default()
        })
        .await?;
    assert_eq!(session_scope, vec![record_b.clone(), expected_a.clone()]);

    let program_scope = store
        .list_runs(ProgramRunListFilter {
            program_id: Some("other".to_owned()),
            ..ProgramRunListFilter::default()
        })
        .await?;
    assert_eq!(program_scope, vec![record_c.clone()]);

    let limited = store
        .list_runs(ProgramRunListFilter {
            limit: 1,
            ..ProgramRunListFilter::default()
        })
        .await?;
    assert_eq!(limited, vec![record_c]);
    Ok(())
}

// Scenario 1 (continued): the limit is clamped to 1..=200 with 50 as the default.
#[tokio::test]
async fn list_runs_clamps_limit_to_default_fifty_and_cap_two_hundred() -> Result<()> {
    let (_directory, _configured, store) = open_store().await?;
    for index in 0..205 {
        let run_id = format!("run-limit-{index:03}");
        let record = run_record(
            &run_id,
            "ws-limit",
            "session-limit",
            "anim",
            "intent-limit",
            ProgramSubcommandClass::Read,
            test_digest('b'),
            "2026-12-14T00:00:00Z",
        );
        store.insert_started(record).await?;
    }

    let default_filter = ProgramRunListFilter {
        workspace_id: Some("ws-limit".to_owned()),
        ..ProgramRunListFilter::default()
    };
    assert_eq!(
        store.list_runs(default_filter.clone()).await?.len(),
        50,
        "limit 0 must default to 50 rows"
    );

    let mut one = default_filter.clone();
    one.limit = 1;
    assert_eq!(store.list_runs(one).await?.len(), 1);

    let mut quarter = default_filter.clone();
    quarter.limit = 25;
    assert_eq!(store.list_runs(quarter).await?.len(), 25);

    let mut capped = default_filter;
    capped.limit = u32::MAX;
    assert_eq!(
        store.list_runs(capped).await?.len(),
        200,
        "limit must clamp to 200 rows"
    );
    Ok(())
}

// Scenario 2: reconcile converts only leftover STARTED rows, atomically and idempotently.
#[tokio::test]
async fn reconcile_startup_started_closes_only_live_rows_and_is_idempotent() -> Result<()> {
    let (_directory, configured, store) = open_store().await?;

    let write_run = run_record(
        "run-write",
        "ws-1",
        "session-1",
        "anim",
        "intent-write",
        ProgramSubcommandClass::Write,
        test_digest('b'),
        "2026-12-14T00:00:00Z",
    );
    let read_run = run_record(
        "run-read",
        "ws-1",
        "session-1",
        "anim",
        "intent-read",
        ProgramSubcommandClass::Read,
        test_digest('c'),
        "2026-12-14T00:00:01Z",
    );
    let done_run = run_record(
        "run-done",
        "ws-1",
        "session-1",
        "anim",
        "intent-done",
        ProgramSubcommandClass::Write,
        test_digest('d'),
        "2026-12-13T23:59:58Z",
    );
    // `write_run` and `read_run` model rows left STARTED by a previous process,
    // so they are not part of this process's live-run registry.
    insert_leftover_started_row(&configured, &write_run).await?;
    insert_leftover_started_row(&configured, &read_run).await?;
    store.insert_started(done_run.clone()).await?;
    finish(
        &store,
        &done_run,
        ProgramOutcome::Succeeded,
        Some(link("succeeded", None)),
        "2026-12-13T23:59:59Z",
    )
    .await?;

    let reconciled = store
        .reconcile_startup_started("2026-12-14T00:00:02Z")
        .await?;
    assert_eq!(reconciled.len(), 2, "only the two STARTED rows are closed");
    let reconciled_ids: BTreeSet<&str> = reconciled
        .iter()
        .map(|record| record.run_id.as_str())
        .collect();
    assert_eq!(
        reconciled_ids,
        BTreeSet::from(["run-write", "run-read"]),
        "reconcile must return exactly the converted rows"
    );
    for record in &reconciled {
        assert_eq!(record.state, ProgramRunState::Finished);
        assert_eq!(record.outcome, Some(ProgramOutcome::OutcomeUnknown));
        assert_eq!(record.finished_at.as_deref(), Some("2026-12-14T00:00:02Z"));
    }

    // The conversion is persisted, not just reflected in the returned values.
    let ledger = store
        .list_runs(ProgramRunListFilter {
            workspace_id: Some("ws-1".to_owned()),
            ..ProgramRunListFilter::default()
        })
        .await?;
    assert_eq!(ledger.len(), 3);
    for run_id in ["run-write", "run-read"] {
        let record = by_run_id(&ledger, run_id);
        assert_eq!(record.state, ProgramRunState::Finished);
        assert_eq!(record.outcome, Some(ProgramOutcome::OutcomeUnknown));
        assert_eq!(record.finished_at.as_deref(), Some("2026-12-14T00:00:02Z"));
    }
    let done = by_run_id(&ledger, "run-done");
    assert_eq!(done.state, ProgramRunState::Finished);
    assert_eq!(done.outcome, Some(ProgramOutcome::Succeeded));
    assert_eq!(done.finished_at.as_deref(), Some("2026-12-13T23:59:59Z"));

    assert!(
        store
            .reconcile_startup_started("2026-12-14T00:00:03Z")
            .await?
            .is_empty(),
        "a second reconciliation must be idempotent"
    );

    // `connect_v0200_fenced` must close anything left STARTED by a previous process.
    let restart_run = run_record(
        "run-restart",
        "ws-1",
        "session-1",
        "anim",
        "intent-restart",
        ProgramSubcommandClass::Write,
        test_digest('e'),
        "2026-12-14T00:00:04Z",
    );
    store.insert_started(restart_run).await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?;
    let ledger = reopened
        .list_runs(ProgramRunListFilter {
            workspace_id: Some("ws-1".to_owned()),
            ..ProgramRunListFilter::default()
        })
        .await?;
    let restart = by_run_id(&ledger, "run-restart");
    assert_eq!(
        restart.state,
        ProgramRunState::Finished,
        "startup must not leave a STARTED row behind"
    );
    assert_eq!(restart.outcome, Some(ProgramOutcome::OutcomeUnknown));
    assert!(restart.finished_at.is_some());
    assert!(
        reopened
            .reconcile_startup_started("2026-12-14T00:00:06Z")
            .await?
            .is_empty(),
        "startup reconciliation must already have closed the orphan"
    );
    Ok(())
}

// Scenario 3: the crash-recovery blocker ignores closed links and read failures.
#[tokio::test]
async fn find_unresolved_unknown_run_tracks_newest_open_recoverable_run() -> Result<()> {
    let (_directory, _configured, store) = open_store().await?;
    let scope = ("ws-1", "session-1", "anim");

    let bad_link_run = run_record(
        "run-bad-link",
        scope.0,
        scope.1,
        scope.2,
        "intent-bad",
        ProgramSubcommandClass::Write,
        test_digest('b'),
        "2026-12-14T00:00:00Z",
    );
    store.insert_started(bad_link_run.clone()).await?;
    finish(
        &store,
        &bad_link_run,
        ProgramOutcome::OutcomeUnknown,
        Some("not-json".to_owned()),
        "2026-12-14T00:00:00.5Z",
    )
    .await?;

    let old_run = run_record(
        "run-old",
        scope.0,
        scope.1,
        scope.2,
        "intent-old",
        ProgramSubcommandClass::Write,
        test_digest('c'),
        "2026-12-14T00:00:01Z",
    );
    store.insert_started(old_run.clone()).await?;
    finish(
        &store,
        &old_run,
        ProgramOutcome::Interrupted,
        Some(link("interrupted", None)),
        "2026-12-14T00:00:01.5Z",
    )
    .await?;

    let new_run = run_record(
        "run-new",
        scope.0,
        scope.1,
        scope.2,
        "intent-new",
        ProgramSubcommandClass::Write,
        test_digest('d'),
        "2026-12-14T00:00:02Z",
    );
    store.insert_started(new_run.clone()).await?;
    finish(
        &store,
        &new_run,
        ProgramOutcome::LocalTimeout,
        Some(link("local_timeout", None)),
        "2026-12-14T00:00:02.5Z",
    )
    .await?;

    // A read interrupted run is not a write-recovery blocker.
    let read_interrupted = run_record(
        "run-read-interrupted",
        scope.0,
        scope.1,
        scope.2,
        "intent-read",
        ProgramSubcommandClass::Read,
        test_digest('e'),
        "2026-12-14T00:00:03Z",
    );
    store.insert_started(read_interrupted.clone()).await?;
    finish(
        &store,
        &read_interrupted,
        ProgramOutcome::Interrupted,
        Some(link("interrupted", None)),
        "2026-12-14T00:00:03.5Z",
    )
    .await?;

    // A reconciled link (`lastRecoveryRunId` + terminal observation) is closed out.
    let closed_run = run_record(
        "run-closed",
        scope.0,
        scope.1,
        scope.2,
        "intent-closed",
        ProgramSubcommandClass::Write,
        test_digest('f'),
        "2026-12-14T00:00:04Z",
    );
    store.insert_started(closed_run.clone()).await?;
    finish(
        &store,
        &closed_run,
        ProgramOutcome::OutcomeUnknown,
        Some(link("succeeded", Some("run-fix-closed"))),
        "2026-12-14T00:00:04.5Z",
    )
    .await?;

    // A recovery id is present but the observation still reports the unknown state,
    // so the prior link is not closed out yet.
    let half_closed = run_record(
        "run-half-closed",
        scope.0,
        scope.1,
        scope.2,
        "intent-half",
        ProgramSubcommandClass::Write,
        test_digest('1'),
        "2026-12-14T00:00:05Z",
    );
    store.insert_started(half_closed.clone()).await?;
    finish(
        &store,
        &half_closed,
        ProgramOutcome::OutcomeUnknown,
        Some(link("outcome_unknown", Some("run-fix-half"))),
        "2026-12-14T00:00:05.5Z",
    )
    .await?;

    let found = store
        .find_unresolved_unknown_run(scope.0, scope.1, scope.2)
        .await?;
    assert_eq!(
        found.as_ref().map(|record| record.run_id.as_str()),
        Some("run-half-closed"),
        "the newest still-open unknown run must block"
    );

    assert!(
        store
            .update_prior_link_recovery(
                "run-half-closed",
                &link("succeeded", Some("run-fix-half-2")),
            )
            .await?,
        "backfilling the prior link must report one updated row"
    );
    let found = store
        .find_unresolved_unknown_run(scope.0, scope.1, scope.2)
        .await?;
    assert_eq!(
        found.as_ref().map(|record| record.run_id.as_str()),
        Some("run-new")
    );

    store
        .update_prior_link_recovery("run-new", &link("succeeded", Some("run-fix-new")))
        .await?;
    let found = store
        .find_unresolved_unknown_run(scope.0, scope.1, scope.2)
        .await?;
    assert_eq!(
        found.as_ref().map(|record| record.run_id.as_str()),
        Some("run-old")
    );

    store
        .update_prior_link_recovery("run-old", &link("succeeded", Some("run-fix-old")))
        .await?;
    let found = store
        .find_unresolved_unknown_run(scope.0, scope.1, scope.2)
        .await?;
    assert_eq!(
        found.as_ref().map(|record| record.run_id.as_str()),
        Some("run-bad-link"),
        "invalid link JSON must stay unresolved and block recovery"
    );

    store
        .update_prior_link_recovery("run-bad-link", &link("succeeded", Some("run-fix-bad")))
        .await?;
    assert!(
        store
            .find_unresolved_unknown_run(scope.0, scope.1, scope.2)
            .await?
            .is_none(),
        "no open recoverable run remains"
    );
    assert!(
        !store
            .update_prior_link_recovery("run-missing", &link("succeeded", Some("run-fix-x")))
            .await?,
        "updating an absent prior run must report false"
    );
    Ok(())
}

// Scenario 4: only successful terminal writes count for the argv idempotency rule.
#[tokio::test]
async fn has_succeeded_write_for_argv_counts_only_successful_finished_writes() -> Result<()> {
    let (_directory, _configured, store) = open_store().await?;
    let (workspace, session, program) = ("ws-1", "session-1", "anim");

    let successful_write = run_record(
        "run-successful-write",
        workspace,
        session,
        program,
        "intent-1",
        ProgramSubcommandClass::Write,
        test_digest('1'),
        "2026-12-14T00:00:00Z",
    );
    store.insert_started(successful_write.clone()).await?;
    finish(
        &store,
        &successful_write,
        ProgramOutcome::Succeeded,
        None,
        "2026-12-14T00:00:01Z",
    )
    .await?;

    let successful_read = run_record(
        "run-successful-read",
        workspace,
        session,
        program,
        "intent-2",
        ProgramSubcommandClass::Read,
        test_digest('2'),
        "2026-12-14T00:00:02Z",
    );
    store.insert_started(successful_read.clone()).await?;
    finish(
        &store,
        &successful_read,
        ProgramOutcome::Succeeded,
        None,
        "2026-12-14T00:00:03Z",
    )
    .await?;

    let failed_write = run_record(
        "run-failed-write",
        workspace,
        session,
        program,
        "intent-3",
        ProgramSubcommandClass::Write,
        test_digest('3'),
        "2026-12-14T00:00:04Z",
    );
    store.insert_started(failed_write.clone()).await?;
    finish(
        &store,
        &failed_write,
        ProgramOutcome::Failed,
        None,
        "2026-12-14T00:00:05Z",
    )
    .await?;

    let unknown_write = run_record(
        "run-unknown-write",
        workspace,
        session,
        program,
        "intent-4",
        ProgramSubcommandClass::Write,
        test_digest('4'),
        "2026-12-14T00:00:06Z",
    );
    store.insert_started(unknown_write.clone()).await?;
    finish(
        &store,
        &unknown_write,
        ProgramOutcome::OutcomeUnknown,
        None,
        "2026-12-14T00:00:07Z",
    )
    .await?;

    let started_write = run_record(
        "run-started-write",
        workspace,
        session,
        program,
        "intent-6",
        ProgramSubcommandClass::Write,
        test_digest('6'),
        "2026-12-14T00:00:08Z",
    );
    store.insert_started(started_write).await?;

    let other_session_write = run_record(
        "run-other-session-write",
        workspace,
        "session-2",
        program,
        "intent-5",
        ProgramSubcommandClass::Write,
        test_digest('5'),
        "2026-12-14T00:00:09Z",
    );
    store.insert_started(other_session_write.clone()).await?;
    finish(
        &store,
        &other_session_write,
        ProgramOutcome::Succeeded,
        None,
        "2026-12-14T00:00:10Z",
    )
    .await?;

    let other_program_write = run_record(
        "run-other-program-write",
        workspace,
        session,
        "other",
        "intent-7",
        ProgramSubcommandClass::Write,
        test_digest('7'),
        "2026-12-14T00:00:11Z",
    );
    store.insert_started(other_program_write.clone()).await?;
    finish(
        &store,
        &other_program_write,
        ProgramOutcome::Succeeded,
        None,
        "2026-12-14T00:00:12Z",
    )
    .await?;

    assert!(
        store
            .has_succeeded_write_for_argv(workspace, session, program, test_digest('1').as_str())
            .await?,
        "the successful write must match its argv digest"
    );
    for (digest, label) in [
        (test_digest('2'), "a read"),
        (test_digest('3'), "a failed write"),
        (test_digest('4'), "an unknown write"),
        (test_digest('5'), "a write in another session"),
        (test_digest('6'), "a STARTED write"),
        (test_digest('7'), "a write for another program"),
    ] {
        assert!(
            !store
                .has_succeeded_write_for_argv(workspace, session, program, digest.as_str())
                .await?,
            "{label} must not satisfy the succeeded-write check"
        );
    }
    assert!(
        store
            .has_succeeded_write_for_argv(
                workspace,
                "session-2",
                program,
                test_digest('5').as_str()
            )
            .await?,
        "the same digest in another session is a distinct scope"
    );
    assert!(
        store
            .has_succeeded_write_for_argv(workspace, session, "other", test_digest('7').as_str())
            .await?,
        "the same digest for another program is a distinct scope"
    );
    Ok(())
}

// Scenario 5 (M2 review P1-1): the automatic startup reconciliation must retain
// the converted records so Task 8 can emit one `ProgramRunUnknown` event per row.
#[tokio::test]
async fn startup_reconciliation_retains_every_converted_record_for_audit() -> Result<()> {
    let (_directory, configured, store) = open_store().await?;

    // Rows left by a previous process are not part of this process's live registry.
    let mut first = run_record(
        "run-retained-first",
        "ws-1",
        "session-1",
        "anim",
        "intent-retained-first",
        ProgramSubcommandClass::Write,
        test_digest('b'),
        "2026-12-14T00:00:00Z",
    );
    first.recovery_of = Some("run-before-first".to_owned());
    first.link_json = Some(link("outcome_unknown", Some("run-fix-old")));
    let mut second = run_record(
        "run-retained-second",
        "ws-2",
        "session-2",
        "other",
        "intent-retained-second",
        ProgramSubcommandClass::Read,
        test_digest('c'),
        "2026-12-14T00:00:01Z",
    );
    second.exit_code = Some(4);
    second.elapsed_ms = Some(99);
    insert_leftover_started_row(&configured, &first).await?;
    insert_leftover_started_row(&configured, &second).await?;

    drop(store);
    let reopened = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?;

    let converted = reopened.take_startup_reconciled_runs().await;
    assert_eq!(
        converted.len(),
        2,
        "startup reconciliation must retain every converted run"
    );
    let ledger = reopened.list_runs(ProgramRunListFilter::default()).await?;
    for (original, retained) in [(&first, &converted[0]), (&second, &converted[1])] {
        // Full 19-column equality with the persisted row: the retained record is
        // the mapped row, not a partial reconstruction.
        let persisted = by_run_id(&ledger, &original.run_id);
        assert_eq!(
            retained, persisted,
            "retained record must equal the persisted 19-column row for {}",
            original.run_id
        );

        let mut expected = (*original).clone();
        expected.state = ProgramRunState::Finished;
        expected.outcome = Some(ProgramOutcome::OutcomeUnknown);
        expected.finished_at = retained.finished_at.clone();
        assert!(
            retained.finished_at.is_some(),
            "reconciliation must stamp a finished_at"
        );
        assert_eq!(
            *retained, expected,
            "only state, outcome, and finished_at may change for {}",
            original.run_id
        );
    }
    assert!(
        reopened.take_startup_reconciled_runs().await.is_empty(),
        "taking the retained records must drain them"
    );
    assert!(
        reopened.take_startup_reconciled_runs().await.is_empty(),
        "a drained slot keeps returning empty"
    );
    Ok(())
}

// Scenario 6 (M2 review P1-2): a second open in the same process must never
// convert a `STARTED` run that the owning store still has in flight.
#[tokio::test]
async fn startup_reconciliation_skips_started_runs_live_in_this_process() -> Result<()> {
    let (_directory, configured, store_a) = open_store().await?;
    let live = run_record(
        "run-live",
        "ws-1",
        "session-1",
        "anim",
        "intent-live",
        ProgramSubcommandClass::Write,
        test_digest('b'),
        "2026-12-14T00:00:00Z",
    );
    store_a.insert_started(live.clone()).await?;

    // Store B opens the same database while store A's write is still running.
    let store_b = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?;
    assert!(
        store_b.take_startup_reconciled_runs().await.is_empty(),
        "startup reconciliation must not convert a live run"
    );
    assert!(
        store_b
            .reconcile_startup_started("2026-12-14T00:00:01Z")
            .await?
            .is_empty(),
        "an explicit reconciliation must also leave live runs alone"
    );
    let ledger = store_b
        .list_runs(ProgramRunListFilter {
            workspace_id: Some("ws-1".to_owned()),
            ..ProgramRunListFilter::default()
        })
        .await?;
    assert_eq!(
        by_run_id(&ledger, "run-live").state,
        ProgramRunState::Started,
        "the live run must remain STARTED"
    );

    // Finishing the run clears its live registration; a leftover row that is no
    // longer live in this process is still converted.
    finish(
        &store_a,
        &live,
        ProgramOutcome::Succeeded,
        Some(link("succeeded", None)),
        "2026-12-14T00:00:02Z",
    )
    .await?;
    assert!(
        store_b
            .reconcile_startup_started("2026-12-14T00:00:03Z")
            .await?
            .is_empty(),
        "the finished run is terminal and cannot be reconciled again"
    );

    let orphan = run_record(
        "run-orphan",
        "ws-1",
        "session-1",
        "anim",
        "intent-orphan",
        ProgramSubcommandClass::Write,
        test_digest('c'),
        "2026-12-14T00:00:04Z",
    );
    insert_leftover_started_row(&configured, &orphan).await?;
    let reconciled = store_b
        .reconcile_startup_started("2026-12-14T00:00:05Z")
        .await?;
    assert_eq!(
        reconciled
            .iter()
            .map(|record| record.run_id.as_str())
            .collect::<Vec<_>>(),
        vec!["run-orphan"],
        "only the non-live leftover row may be converted"
    );
    Ok(())
}

// Scenario 7 (M2 review P2.1): `insert_started` only admits `STARTED` rows, so a
// finished-without-outcome record cannot evade both the recovery blocker and the
// repeat-write check.
#[tokio::test]
async fn insert_started_rejects_records_that_are_already_finished() -> Result<()> {
    let (_directory, _configured, store) = open_store().await?;
    let mut record = run_record(
        "run-not-started",
        "ws-1",
        "session-1",
        "anim",
        "intent-not-started",
        ProgramSubcommandClass::Write,
        test_digest('b'),
        "2026-12-14T00:00:00Z",
    );
    record.state = ProgramRunState::Finished;
    assert!(
        store.insert_started(record).await.is_err(),
        "insert_started must reject a record whose state is not STARTED"
    );
    assert!(
        store
            .list_runs(ProgramRunListFilter::default())
            .await?
            .is_empty(),
        "the rejected record must not reach the ledger"
    );
    Ok(())
}

// Scenario 8 (M2 review P2.2 + M5 review P0-1): closing a link is fail-closed;
// only explicit reconciliation-closing outcomes (`succeeded` or `not_found`)
// close the prior run, never error/blocker/ambiguous/malformed observations.
#[tokio::test]
async fn find_unresolved_unknown_run_fails_closed_for_unrecognized_observations() -> Result<()> {
    let (_directory, _configured, store) = open_store().await?;

    let blocking = [
        ("run-empty-observation", "", "ws-empty"),
        ("run-pending-observation", "pending", "ws-pending"),
        (
            "run-capitalized-observation",
            "OutcomeUnknown",
            "ws-capitalized",
        ),
        ("run-failed-observation", "failed", "ws-failed"),
        (
            "run-service-unavailable-observation",
            "service_unavailable",
            "ws-service-unavailable",
        ),
        ("run-auth-denied-observation", "auth_denied", "ws-auth-denied"),
        ("run-invalid-observation", "invalid", "ws-invalid"),
        ("run-conflict-observation", "conflict", "ws-conflict"),
        ("run-blocked-observation", "blocked", "ws-blocked"),
        (
            "run-approval-required-observation",
            "approval_required",
            "ws-approval-required",
        ),
        (
            "run-outcome-unknown-observation",
            "outcome_unknown",
            "ws-outcome-unknown",
        ),
        (
            "run-local-timeout-observation",
            "local_timeout",
            "ws-local-timeout",
        ),
        ("run-interrupted-observation", "interrupted", "ws-interrupted"),
    ];
    for (run_id, observation, workspace) in blocking {
        let record = run_record(
            run_id,
            workspace,
            "session-1",
            "anim",
            "intent-1",
            ProgramSubcommandClass::Write,
            test_digest('b'),
            "2026-12-14T00:00:00Z",
        );
        store.insert_started(record.clone()).await?;
        finish(
            &store,
            &record,
            ProgramOutcome::OutcomeUnknown,
            Some(link(observation, Some("run-recovery"))),
            "2026-12-14T00:00:01Z",
        )
        .await?;
        let found = store
            .find_unresolved_unknown_run(workspace, "session-1", "anim")
            .await?;
        assert_eq!(
            found.as_ref().map(|record| record.run_id.as_str()),
            Some(run_id),
            "observation {observation:?} must not close the link"
        );
    }

    // Only `succeeded` or `not_found` (paired with a non-empty recovery run id)
    // close the prior link.
    for (run_id, observation, workspace) in [
        ("run-succeeded-observation", "succeeded", "ws-succeeded"),
        ("run-not-found-observation", "not_found", "ws-not-found"),
    ] {
        let closing = run_record(
            run_id,
            workspace,
            "session-1",
            "anim",
            "intent-1",
            ProgramSubcommandClass::Write,
            test_digest('c'),
            "2026-12-14T00:00:00Z",
        );
        store.insert_started(closing.clone()).await?;
        finish(
            &store,
            &closing,
            ProgramOutcome::OutcomeUnknown,
            Some(link(observation, Some("run-recovery"))),
            "2026-12-14T00:00:01Z",
        )
        .await?;
        assert!(
            store
                .find_unresolved_unknown_run(workspace, "session-1", "anim")
                .await?
                .is_none(),
            "observation {observation:?} must close the prior link"
        );
    }
    Ok(())
}

// Scenario 9 (M2 review P2.3): the candidate scan is bounded so a long-lived
// ledger cannot make the recovery blocker unbounded.
#[tokio::test]
async fn find_unresolved_unknown_run_bounds_candidate_scan_to_two_hundred_rows() -> Result<()> {
    let (_directory, _configured, store) = open_store().await?;
    let (workspace, session, program) = ("ws-bound", "session-bound", "anim");

    let oldest_open = run_record(
        "run-bound-oldest-open",
        workspace,
        session,
        program,
        "intent-bound-oldest",
        ProgramSubcommandClass::Write,
        test_digest('b'),
        "2026-12-13T23:59:59Z",
    );
    store.insert_started(oldest_open.clone()).await?;
    finish(
        &store,
        &oldest_open,
        ProgramOutcome::OutcomeUnknown,
        Some(link("outcome_unknown", None)),
        "2026-12-13T23:59:59.5Z",
    )
    .await?;

    for index in 0..200 {
        let run_id = format!("run-bound-closed-{index:03}");
        let record = run_record(
            &run_id,
            workspace,
            session,
            program,
            "intent-bound-closed",
            ProgramSubcommandClass::Write,
            test_digest('c'),
            &format!("2026-12-14T00:{:02}:{:02}Z", index / 60, index % 60),
        );
        store.insert_started(record.clone()).await?;
        finish(
            &store,
            &record,
            ProgramOutcome::OutcomeUnknown,
            Some(link("succeeded", Some("run-bound-recovery"))),
            "2026-12-14T00:04:00Z",
        )
        .await?;
    }

    assert!(
        store
            .find_unresolved_unknown_run(workspace, session, program)
            .await?
            .is_none(),
        "the scan must stop after the two hundred newest candidates"
    );

    // An unresolved candidate inside the newest window is still detected.
    assert!(
        store
            .update_prior_link_recovery(
                "run-bound-closed-199",
                &link("outcome_unknown", Some("run-bound-recovery")),
            )
            .await?
    );
    let found = store
        .find_unresolved_unknown_run(workspace, session, program)
        .await?;
    assert_eq!(
        found.as_ref().map(|record| record.run_id.as_str()),
        Some("run-bound-closed-199"),
        "an unresolved candidate inside the bounded window must block"
    );
    Ok(())
}

// Scenario 10 (M2 review P2.4a): `find_unresolved_unknown_run` only considers
// terminal rows; a live STARTED row must not be mistaken for a recovery blocker.
#[tokio::test]
async fn find_unresolved_unknown_run_ignores_started_rows() -> Result<()> {
    let (_directory, _configured, store) = open_store().await?;
    let record = run_record(
        "run-started-candidate",
        "ws-started",
        "session-1",
        "anim",
        "intent-started",
        ProgramSubcommandClass::Write,
        test_digest('b'),
        "2026-12-14T00:00:00Z",
    );
    store.insert_started(record.clone()).await?;
    assert!(
        store
            .find_unresolved_unknown_run("ws-started", "session-1", "anim")
            .await?
            .is_none(),
        "a STARTED row is not a finished unknown run"
    );

    finish(
        &store,
        &record,
        ProgramOutcome::OutcomeUnknown,
        Some(link("outcome_unknown", None)),
        "2026-12-14T00:00:01Z",
    )
    .await?;
    assert_eq!(
        store
            .find_unresolved_unknown_run("ws-started", "session-1", "anim")
            .await?
            .as_ref()
            .map(|record| record.run_id.as_str()),
        Some("run-started-candidate"),
        "the same row blocks once it is finished with an open unknown outcome"
    );
    Ok(())
}

// Scenario 11 (M2 review P2.4c): a malformed row aborts the whole BEGIN IMMEDIATE
// batch, leaving every other STARTED row untouched for a later retry.
#[tokio::test]
async fn failed_reconciliation_rolls_back_the_whole_batch() -> Result<()> {
    let (_directory, configured, store) = open_store().await?;
    let good = run_record(
        "run-batch-good",
        "ws-batch",
        "session-batch",
        "anim",
        "intent-batch-good",
        ProgramSubcommandClass::Write,
        test_digest('b'),
        "2026-12-14T00:00:01Z",
    );
    let corrupt = run_record(
        "run-batch-corrupt",
        "ws-corrupt",
        "session-corrupt",
        "anim",
        "intent-batch-corrupt",
        ProgramSubcommandClass::Write,
        test_digest('c'),
        "2026-12-14T00:00:02Z",
    );
    insert_leftover_started_row(&configured, &good).await?;
    insert_leftover_started_row(&configured, &corrupt).await?;

    // `elapsed_ms` is nullable, so raw SQL can persist a value that cannot be
    // mapped back into `u64`; reconciliation must fail closed and roll back.
    let pool = raw_pool(&configured).await?;
    sqlx::query("UPDATE program_runs_v1 SET elapsed_ms = -1 WHERE run_id = ?")
        .bind("run-batch-corrupt")
        .execute(&pool)
        .await?;
    pool.close().await;

    assert!(
        store
            .reconcile_startup_started("2026-12-14T00:00:03Z")
            .await
            .is_err(),
        "a malformed row must fail reconciliation instead of being skipped"
    );

    let ledger = store
        .list_runs(ProgramRunListFilter {
            workspace_id: Some("ws-batch".to_owned()),
            ..ProgramRunListFilter::default()
        })
        .await?;
    assert_eq!(
        by_run_id(&ledger, "run-batch-good"),
        &good,
        "the already-updated row must roll back to its original STARTED values"
    );

    let pool = raw_pool(&configured).await?;
    let corrupt_state: String =
        sqlx::query_scalar("SELECT state FROM program_runs_v1 WHERE run_id = ?")
            .bind("run-batch-corrupt")
            .fetch_one(&pool)
            .await?;
    assert_eq!(
        corrupt_state, "STARTED",
        "the malformed row must remain untouched"
    );

    // Repairing the row lets a later reconciliation close both in one batch.
    sqlx::query("UPDATE program_runs_v1 SET elapsed_ms = NULL WHERE run_id = ?")
        .bind("run-batch-corrupt")
        .execute(&pool)
        .await?;
    pool.close().await;
    let reconciled = store
        .reconcile_startup_started("2026-12-14T00:00:04Z")
        .await?;
    assert_eq!(
        reconciled
            .iter()
            .map(|record| record.run_id.as_str())
            .collect::<Vec<_>>(),
        vec!["run-batch-good", "run-batch-corrupt"],
        "after repair the whole batch converts in started_at order"
    );
    Ok(())
}

// v0.30.2 scenario: STARTED -> RUNNING promotion persists the handle id, keeps
// the run live for a terminal transition, and never reopens terminal rows.
#[tokio::test]
async fn mark_running_transitions_started_to_running_with_handle_id_and_blocks_finished_retransition(
) -> Result<()> {
    let (_directory, _configured, store) = open_store().await?;

    let record = run_record(
        "run-running",
        "ws-1",
        "session-1",
        "anim",
        "intent-running",
        ProgramSubcommandClass::Write,
        test_digest('e'),
        "2026-12-14T00:00:10Z",
    );
    store.insert_started(record.clone()).await?;

    assert!(
        store
            .mark_running(MarkProgramRunRunning {
                run_id: record.run_id.clone(),
                handle_id: "handle_01".to_owned(),
            })
            .await?,
        "a live STARTED row must promote to RUNNING"
    );

    let listed = store.list_runs(ProgramRunListFilter::default()).await?;
    let running = by_run_id(&listed, "run-running");
    assert_eq!(running.state, ProgramRunState::Running);
    assert_eq!(running.handle_id.as_deref(), Some("handle_01"));
    assert_eq!(running.finished_at, None);
    assert_eq!(running.artifact_refs_json, None);

    // RUNNING is still live, so the terminal transition must be accepted and
    // must persist the artifact reference alongside the handle id.
    assert!(
        store
            .mark_finished(MarkProgramRunFinished {
                run_id: record.run_id.clone(),
                outcome: ProgramOutcome::Succeeded,
                exit_code: Some(0),
                elapsed_ms: 900,
                link_json: Some(link("succeeded", None)),
                artifact_refs_json: Some("{\"artifact_id\":\"run-running\"}".to_owned()),
                finished_at: "2026-12-14T00:00:11Z".to_owned(),
            })
            .await?,
        "a RUNNING row must be closeable"
    );

    let listed = store.list_runs(ProgramRunListFilter::default()).await?;
    let finished = by_run_id(&listed, "run-running");
    assert_eq!(finished.state, ProgramRunState::Finished);
    assert_eq!(finished.outcome, Some(ProgramOutcome::Succeeded));
    assert_eq!(finished.handle_id.as_deref(), Some("handle_01"));
    assert_eq!(
        finished.artifact_refs_json.as_deref(),
        Some("{\"artifact_id\":\"run-running\"}")
    );
    assert_eq!(
        finished.finished_at.as_deref(),
        Some("2026-12-14T00:00:11Z")
    );

    // Terminal rows must never be reopened or re-promoted.
    assert!(
        store
            .mark_running(MarkProgramRunRunning {
                run_id: record.run_id.clone(),
                handle_id: "handle_02".to_owned(),
            })
            .await
            .is_err(),
        "a FINISHED row must not be promoted back to RUNNING"
    );
    assert!(
        !store
            .mark_finished(MarkProgramRunFinished {
                run_id: record.run_id.clone(),
                outcome: ProgramOutcome::Failed,
                exit_code: Some(1),
                elapsed_ms: 1,
                link_json: None,
                artifact_refs_json: None,
                finished_at: "2026-12-14T00:00:12Z".to_owned(),
            })
            .await?,
        "a terminal transition must never be overwritten"
    );
    Ok(())
}

// v0.30.2 scenario: startup reconciliation closes both leftover STARTED rows and
// leftover RUNNING rows whose owning process is gone.
#[tokio::test]
async fn reconcile_startup_started_closes_both_started_and_running_rows_atomically() -> Result<()> {
    let (_directory, configured, store) = open_store().await?;

    let started = run_record(
        "run-left-started",
        "ws-1",
        "session-1",
        "anim",
        "intent-left-started",
        ProgramSubcommandClass::Read,
        test_digest('f'),
        "2026-12-14T00:00:01Z",
    );
    let mut running = run_record(
        "run-left-running",
        "ws-1",
        "session-1",
        "other",
        "intent-left-running",
        ProgramSubcommandClass::Write,
        test_digest('1'),
        "2026-12-14T00:00:02Z",
    );
    running.state = ProgramRunState::Running;
    running.handle_id = Some("handle_legacy".to_owned());

    // Simulated crash leftovers: rows exist on disk but are not owned by any live
    // run in this process.
    insert_leftover_started_row(&configured, &started).await?;
    insert_leftover_started_row(&configured, &running).await?;

    drop(store);
    let reopened = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?;

    let reconciled = reopened.take_startup_reconciled_runs().await;
    let reconciled_ids: Vec<&str> = reconciled
        .iter()
        .map(|record| record.run_id.as_str())
        .collect();
    assert_eq!(
        reconciled_ids,
        vec!["run-left-started", "run-left-running"],
        "startup reconciliation must close STARTED and RUNNING rows in started_at order"
    );
    for record in &reconciled {
        assert_eq!(record.state, ProgramRunState::Finished);
        assert_eq!(record.outcome, Some(ProgramOutcome::OutcomeUnknown));
        assert!(record.finished_at.is_some());
    }
    assert_eq!(
        by_run_id(&reconciled, "run-left-running").handle_id.as_deref(),
        Some("handle_legacy"),
        "the promoted handle id must survive reconciliation"
    );

    // The crashed RUNNING write must be discoverable for recovery, exactly like
    // a crashed STARTED row.
    let discovered_running = reopened
        .find_unresolved_unknown_run("ws-1", "session-1", "other")
        .await?;
    assert_eq!(
        discovered_running
            .as_ref()
            .map(|record| record.run_id.as_str()),
        Some("run-left-running")
    );
    let discovered_started = reopened
        .find_unresolved_unknown_run("ws-1", "session-1", "anim")
        .await?;
    assert_eq!(
        discovered_started
            .as_ref()
            .map(|record| record.run_id.as_str()),
        Some("run-left-started")
    );
    Ok(())
}

// v0.30.1 ledger upgrade: a pre-existing database whose `program_runs_v1` lacks
// the v0.30.2 columns must gain them additively, keep old rows readable with
// NULL handle/artifact references, and stay idempotent across repeated opens.
#[tokio::test]
async fn legacy_v0301_ledger_gains_v0302_columns_additively_and_reads_null_as_none() -> Result<()> {
    let (_directory, configured, store) = open_store().await?;
    drop(store);

    // Roll the ledger back to its genuine v0.30.1 shape (19 columns) and insert a
    // row that predates the v0.30.2 lifecycle columns.
    let pool = raw_pool(&configured).await?;
    sqlx::query("ALTER TABLE program_runs_v1 DROP COLUMN artifact_refs_json")
        .execute(&pool)
        .await?;
    sqlx::query("ALTER TABLE program_runs_v1 DROP COLUMN handle_id")
        .execute(&pool)
        .await?;
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('program_runs_v1') ORDER BY cid")
            .fetch_all(&pool)
            .await?;
    assert!(
        !columns.iter().any(|column| column == "handle_id")
            && !columns.iter().any(|column| column == "artifact_refs_json"),
        "the fixture must model a genuine v0.30.1 ledger"
    );
    sqlx::query(
        "INSERT INTO program_runs_v1 (\
             run_id, workspace_id, session_id, task_id, program_id, registry_digest, \
             subcommand, classification, argv_json, argv_digest, intent_id, recovery_of, \
             state, outcome, exit_code, elapsed_ms, link_json, started_at, finished_at\
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind("run-legacy")
    .bind("ws-1")
    .bind("session-1")
    .bind("task-1")
    .bind("anim")
    .bind(test_digest('a').as_str())
    .bind("shot generate")
    .bind("write")
    .bind("[\"shot\",\"generate\"]")
    .bind(test_digest('b').as_str())
    .bind("intent-legacy")
    .bind(Option::<String>::None)
    .bind("FINISHED")
    .bind("succeeded")
    .bind(0_i32)
    .bind(10_i64)
    .bind(Option::<String>::None)
    .bind("2026-12-14T00:00:00Z")
    .bind("2026-12-14T00:00:01Z")
    .execute(&pool)
    .await?;
    pool.close().await;

    let reopened = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?;
    let listed = reopened.list_runs(ProgramRunListFilter::default()).await?;
    assert_eq!(listed.len(), 1);
    let legacy = by_run_id(&listed, "run-legacy");
    assert_eq!(legacy.state, ProgramRunState::Finished);
    assert_eq!(legacy.outcome, Some(ProgramOutcome::Succeeded));
    assert_eq!(
        legacy.handle_id, None,
        "a v0.30.1 row must read back with no background handle"
    );
    assert_eq!(
        legacy.artifact_refs_json, None,
        "a v0.30.1 row must read back with no artifact references"
    );

    // Re-opening applies the same additive migration again without duplicating
    // columns or rewriting rows.
    drop(reopened);
    let relisted_store = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?;
    let relisted = relisted_store
        .list_runs(ProgramRunListFilter::default())
        .await?;
    assert_eq!(relisted, listed, "the additive migration must be idempotent");
    Ok(())
}
