//! Smoke coverage for the additive `program_runs_v1` ledger store and its
//! startup reconciliation of orphaned `STARTED` rows.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::Result;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ApprovalTtlPolicy, ProgramOutcome, ProgramRunLink, ProgramRunRecord, ProgramRunState,
    ProgramSubcommandClass, SecurityDigest,
};
use zen_agent_ports::{MarkProgramRunFinished, ProgramRunListFilter, ProgramRunStorePort};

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

    // A fresh read must round-trip every one of the nineteen DDL columns.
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
async fn reconcile_startup_started_closes_only_started_rows_and_is_idempotent() -> Result<()> {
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
    store.insert_started(write_run.clone()).await?;
    store.insert_started(read_run.clone()).await?;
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
