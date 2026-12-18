use super::*;

/// Task 10 Step 1 case 1: the recovery guard blocks a non-recovery write,
/// demands the prior `intent_id` for a recovery subcommand, binds `recovery_of`
/// server-side, backfills the prior link, and releases the block.
#[tokio::test]
async fn fixed_program_reconcile_guard_blocks_non_recovery_write_and_binds_recovery_of_server_side(
) -> Result<()> {
    let harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let prior = harness.seed_unknown_write("intent_prior").await?;

    // 1. A plain write while the prior run is unresolved is rejected before any
    //    approval request and never reaches spawn.
    let blocked = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(
        blocked.admission, "rejected",
        "a blocked write must be rejected during admission, before an approval card"
    );
    let blocked_error = blocked.error.clone().unwrap_or_default();
    assert!(
        blocked_error.contains("program.reconcile_required"),
        "a blocked write must be rejected with program.reconcile_required: {blocked_error}"
    );
    assert!(
        blocked_error.contains(&prior.run_id)
            && blocked_error.contains(&prior.intent_id)
            && blocked_error.contains("pipeline reconcile"),
        "reconcile_required error must carry prior_run_id, intent_id, and next_read: {blocked_error}"
    );
    assert!(
        harness.witness_lines().is_empty(),
        "a blocked write must never spawn the child"
    );
    let runs_after_block = harness.runs().await?;
    assert!(
        !runs_after_block
            .iter()
            .any(|run| run.state == ProgramRunState::Started),
        "a blocked write must leave no STARTED ledger row"
    );
    let reconcile_events: Vec<_> = harness
        .events()
        .await?
        .into_iter()
        .filter(|event| event.event_kind == RuntimeEventKind::ProgramReconcileRequired)
        .collect();
    assert!(
        !reconcile_events.is_empty(),
        "a blocked write must emit ProgramReconcileRequired"
    );
    let payload: serde_json::Value = serde_json::from_str(&reconcile_events[0].payload_json)?;
    assert_eq!(payload["prior_run_id"], prior.run_id);
    assert_eq!(payload["next_read"], "pipeline reconcile");

    // 2. A recovery subcommand without the prior intent id is rejected.
    let missing_intent = harness
        .call(&["pipeline", "resume"], serde_json::json!({}), true)
        .await?;
    assert_eq!(missing_intent.admission, "rejected");
    let missing_intent_error = missing_intent.error.clone().unwrap_or_default();
    assert!(
        missing_intent_error.contains("program.intent_required"),
        "a recovery write without the prior intent id must be rejected: {missing_intent_error}"
    );
    assert!(harness.witness_lines().is_empty());

    // 3. Read polling stays available while blocked, carrying prior context.
    let poll = harness
        .call(&["pipeline", "status"], serde_json::json!({}), true)
        .await?;
    assert!(
        poll.error.is_none(),
        "read polling must stay allowed while a prior write is unresolved: {:?}",
        poll.error
    );
    let poll_output = poll.output.expect("read polling must dispatch");
    assert_eq!(poll_output["outcome"], "succeeded");

    // 4. Read-only reconcile with the matching intent id resolves the prior run
    //    and binds recovery_of server-side. The read Session grant from the poll
    //    above makes this a reusable (un-prompted) call.
    let reconcile = harness
        .call(
            &["pipeline", "reconcile"],
            serde_json::json!({"intent_id": "intent_prior"}),
            true,
        )
        .await?;
    assert_eq!(reconcile.admission, "reusable");
    let output = reconcile.output.expect("reconcile must dispatch");
    assert_eq!(
        output["recovery_of"], prior.run_id,
        "recovery_of must be bound to the prior run server-side"
    );
    assert_eq!(output["intent_id"], "intent_prior");
    assert_eq!(output["run_id"].as_str().is_some(), true);

    let reconciled_runs = harness.runs().await?;
    let reconcile_run = reconciled_runs
        .iter()
        .find(|run| Some(run.run_id.as_str()) == output["run_id"].as_str())
        .expect("the reconcile run must be persisted");
    assert_eq!(reconcile_run.recovery_of.as_deref(), Some(prior.run_id.as_str()));
    assert_eq!(reconcile_run.state, ProgramRunState::Finished);

    let backfilled = reconciled_runs
        .iter()
        .find(|run| run.run_id == prior.run_id)
        .expect("prior run");
    let link: serde_json::Value =
        serde_json::from_str(backfilled.link_json.as_deref().expect("backfilled link"))?;
    assert_eq!(link["lastRecoveryRunId"], reconcile_run.run_id);
    assert_eq!(link["lastObservation"], "succeeded");

    let recovered_events: Vec<_> = harness
        .events()
        .await?
        .into_iter()
        .filter(|event| event.event_kind == RuntimeEventKind::ProgramRunRecovered)
        .collect();
    assert!(
        !recovered_events.is_empty(),
        "a definite recovery outcome must emit ProgramRunRecovered"
    );

    // 5. The write block is released: the next write is admitted again.
    let unblocked = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(unblocked.admission, "approved");
    assert!(
        unblocked.error.is_none(),
        "the write block must be released after a definite recovery: {:?}",
        unblocked.error
    );
    assert_eq!(
        unblocked.output.as_ref().and_then(|o| o["outcome"].as_str()),
        Some("succeeded")
    );
    assert!(
        !harness.witness_lines().is_empty(),
        "the released write must reach the child"
    );
    Ok(())
}

/// Task 10 Step 1 case 2: `STARTED` lands before spawn, every error path closes
/// the row, the write lock is released, and stale approvals are rejected.
#[tokio::test]
async fn fixed_program_write_continuation_inserts_started_before_spawn_and_rejects_stale_approval(
) -> Result<()> {
    let harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let success = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert!(success.error.is_none(), "{:?}", success.error);
    let output = success.output.expect("approved write output");
    assert_eq!(output["classification"], "write");
    assert_eq!(output["write_in_flight"], false);
    assert_eq!(output["run_id"].as_str().is_some(), true);
    assert!(
        !harness.witness_lines().is_empty(),
        "the approved write must reach the child"
    );

    let runs = harness.runs().await?;
    let started = runs
        .iter()
        .find(|run| Some(run.run_id.as_str()) == output["run_id"].as_str())
        .expect("STARTED row persisted");
    assert_eq!(started.state, ProgramRunState::Finished);
    assert_eq!(started.subcommand, "shot generate");
    assert_eq!(started.classification, ProgramSubcommandClass::Write);
    assert_eq!(
        started.argv_digest,
        zen_agent_domain::canonical_argv_digest(&["shot".to_owned(), "generate".to_owned()]),
        "the ledger must persist the MODEL argv digest so duplicate detection cannot be bypassed"
    );
    assert_eq!(
        harness
            .fixture
            .program_run_store
            .list_runs(ProgramRunListFilter::default())
            .await?
            .iter()
            .filter(|run| run.state == ProgramRunState::Started)
            .count(),
        0,
        "no row may be left STARTED"
    );
    let usage = harness.service().program_write_lock_held_for_test(
        &harness.fixture.session.workspace_id,
        &harness.fixture.session.session_id.0.to_string(),
        "anim",
    );
    assert!(!usage, "the write lock must be released after dispatch");

    // A duplicate successful write now demands repeat_reason.
    let duplicate = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(duplicate.admission, "rejected");
    assert!(
        duplicate
            .error
            .unwrap_or_default()
            .contains("program.repeat_reason_required"),
        "a duplicate write must be rejected by the repeat_reason guard"
    );

    // An ambiguous exit still closes the row, releases the lock, and emits the
    // `program.run.unknown` audit event.
    let ambiguous = build_harness(|_exe, witness| go_script(witness, 8, "[]", "")).await?;
    let ambiguous_call = ambiguous
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert!(ambiguous_call.error.is_none(), "{:?}", ambiguous_call.error);
    let ambiguous_output = ambiguous_call.output.expect("ambiguous write output");
    assert_eq!(ambiguous_output["outcome"], "outcome_unknown");
    let ambiguous_runs = ambiguous.runs().await?;
    let ambiguous_run = ambiguous_runs
        .iter()
        .find(|run| Some(run.run_id.as_str()) == ambiguous_output["run_id"].as_str())
        .expect("ambiguous run row");
    assert_eq!(ambiguous_run.state, ProgramRunState::Finished);
    assert_eq!(ambiguous_run.outcome, Some(ProgramOutcome::OutcomeUnknown));
    assert!(
        !ambiguous.service().program_write_lock_held_for_test(
            &ambiguous.fixture.session.workspace_id,
            &ambiguous.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the write lock must be released after an ambiguous result"
    );
    assert!(
        ambiguous
            .events()
            .await?
            .iter()
            .any(|event| event.event_kind == RuntimeEventKind::ProgramRunUnknown),
        "an unknown outcome must emit ProgramRunUnknown"
    );

    // Registry digest drift between approval and dispatch is a stale approval.
    let stale_registry = build_harness(|_exe, witness| default_script(witness)).await?;
    let pending = stale_registry
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    assert_eq!(pending.admission, "waiting");
    let pending_request_id = pending.request_id.expect("pending approval request id");
    stale_registry
        .approve_request(&pending_request_id)
        .await?;
    let mut drifted_snapshot = stale_registry
        .fixture
        .program_registry
        .inner
        .read()
        .await
        .clone();
    drifted_snapshot.registry_digest =
        SecurityDigest::parse(format!("sha256:{}", "6".repeat(64)))?;
    *stale_registry.fixture.program_registry.inner.write().await = drifted_snapshot;
    let stale_error = stale_registry
        .resume_and_dispatch(&pending_request_id)
        .await
        .expect_err("registry drift must reject the approved continuation");
    assert!(
        stale_error.to_string().contains("program.approval_stale"),
        "registry drift must report approval_stale: {stale_error}"
    );
    assert!(
        stale_registry.runs().await?.is_empty(),
        "a stale approval must not create a ledger row"
    );

    // Binding drift with an unchanged registry digest (here: the registration
    // timeout was edited after approval) is also a stale approval.
    let stale_binding = build_harness(|_exe, witness| default_script(witness)).await?;
    let pending = stale_binding
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    assert_eq!(pending.admission, "waiting");
    let pending_request_id = pending.request_id.expect("pending approval request id");
    stale_binding.approve_request(&pending_request_id).await?;
    let mut drifted_snapshot = stale_binding
        .fixture
        .program_registry
        .inner
        .read()
        .await
        .clone();
    drifted_snapshot
        .programs
        .get_mut("anim")
        .expect("anim registration")
        .timeout_secs = 9;
    *stale_binding.fixture.program_registry.inner.write().await = drifted_snapshot;
    let stale_error = stale_binding
        .resume_and_dispatch(&pending_request_id)
        .await
        .expect_err("binding drift must reject the approved continuation");
    assert!(
        stale_error.to_string().contains("program.approval_stale"),
        "binding drift must report approval_stale: {stale_error}"
    );
    assert!(
        stale_binding.runs().await?.is_empty(),
        "a binding drift must not create a ledger row"
    );
    Ok(())
}

/// Progress lines are forwarded to the journal as redacted `program.run.progress`.
#[tokio::test]
async fn fixed_program_write_forwards_redacted_progress_events_to_the_journal() -> Result<()> {
    let harness = build_harness(|_exe, witness| {
        go_script(witness, 0, "[]", stderr_secret_line())
    })
    .await?;
    let write = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert!(write.error.is_none(), "{:?}", write.error);
    let progress: Vec<_> = harness
        .events()
        .await?
        .into_iter()
        .filter(|event| event.event_kind == RuntimeEventKind::ProgramRunProgress)
        .collect();
    assert!(
        !progress.is_empty(),
        "stderr progress must be forwarded to the journal"
    );
    for event in progress {
        assert!(
            event.payload_json.contains("line_redacted"),
            "progress must carry a redacted line: {}",
            event.payload_json
        );
        assert!(
            !event.payload_json.contains(PROGRESS_SENTINEL),
            "progress must never leak the configured secret: {}",
            event.payload_json
        );
    }
    assert_eq!(
        harness.fixture.observer_hub.len(),
        0,
        "the observer registration must be released after dispatch"
    );
    Ok(())
}

/// Cancelling the turn *after* the child spawned must let the native adapter
/// finish its two-phase interrupt instead of the coordinator racing the token
/// and dropping the activation future. The run closes as `interrupted` and the
/// write scope is released.
#[tokio::test]
async fn fixed_program_write_cancellation_uses_the_graceful_interrupt_result() -> Result<()> {
    let harness = build_harness(|_exe, witness| {
        go_script(witness, 0, "[]", hang_line())
    })
    .await?;
    let pending = harness
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    assert_eq!(pending.admission, "waiting");
    let request_id = pending.request_id.expect("pending approval request id");
    harness.approve_request(&request_id).await?;
    let continuation = harness
        .service()
        .resume_registered_for_test(&request_id)
        .await?;

    let registry = TurnCancellationRegistry::new(4);
    let context = registry.register(
        TurnKey {
            session_id: harness.fixture.session.session_id.0.to_string(),
            turn_id: "turn-task10-cancel".to_owned(),
        },
        harness.fixture.task.task_id.0.to_string(),
    )?;
    let token = context.cancellation_token();

    let dispatch = harness.dispatch_with_turn_context(continuation, Some(&context));
    tokio::pin!(dispatch);
    let cancel_once_spawned = async {
        loop {
            if !harness.witness_lines().is_empty() {
                // `STARTED` must already be durable by the time the child ran.
                let runs = harness.runs().await.expect("ledger query");
                assert!(
                    runs.iter().any(|run| run.state == ProgramRunState::Started),
                    "STARTED must be persisted before the child spawns"
                );
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        token.cancel();
    };
    tokio::select! {
        result = &mut dispatch => {
            panic!("dispatch finished before cancellation: {:?}", result.map(|value| value["outcome"].clone()));
        }
        _ = cancel_once_spawned => {}
    }
    let output = dispatch.await?;
    assert_eq!(output["outcome"], "interrupted");
    assert_eq!(output["reason_code"], "program.interrupted");
    let runs = harness.runs().await?;
    let run = runs
        .iter()
        .find(|run| Some(run.run_id.as_str()) == output["run_id"].as_str())
        .expect("cancelled run row");
    assert_eq!(run.state, ProgramRunState::Finished);
    assert_eq!(run.outcome, Some(ProgramOutcome::Interrupted));
    assert!(
        !harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "a cancelled write must release the write lock"
    );
    Ok(())
}

/// M5 review regressions:
/// 1. A failed/unavailable `reconcile` (`service_unavailable`, exit 7) must NOT
///    close the prior unresolved run or unblock new writes.
/// 2. An ambiguous exit (8) with non-JSON stdout must stay `outcome_unknown`.
/// 3. Reconcile omitting `intent_id` binds `prior.intent_id` into the approval
///    summary & persisted `normalized_input_json`, and a mismatched `intent_id`
///    fails with `program.intent_required`.
#[tokio::test]
async fn fixed_program_failed_reconcile_stays_blocked_and_recovery_intent_binds_early(
) -> Result<()> {
    // 1. Failing reconcile (exit 7 => service_unavailable) keeps the write gate closed.
    let failing = build_harness(|_exe, witness| go_script(witness, 7, "[]", "")).await?;
    let prior = failing.seed_unknown_write("intent_prior").await?;

    // Wrong intent_id on reconcile must fail before creating any approval.
    let mismatched = failing
        .call(
            &["pipeline", "reconcile"],
            serde_json::json!({"intent_id": "intent_wrong"}),
            false,
        )
        .await?;
    assert_eq!(mismatched.admission, "rejected");
    assert!(
        mismatched
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.intent_required"),
        "reconcile with wrong intent_id must be rejected: {:?}",
        mismatched.error
    );

    // Reconcile omitting `intent_id` binds `prior.intent_id` on the approval
    // card and persisted normalized input, then executes exit 7 (`service_unavailable`).
    let pending_reconcile = failing
        .call(&["pipeline", "reconcile"], serde_json::json!({}), false)
        .await?;
    assert_eq!(pending_reconcile.admission, "waiting");
    let req_id = pending_reconcile.request_id.expect("reconcile approval");
    let parsed_req_id = zen_agent_domain::ScopedApprovalRequestId::parse(&req_id)?;
    let stored_req = failing
        .fixture
        .authority
        .get_scoped_request(&parsed_req_id)
        .await?
        .expect("stored approval request");
    let arg_shape: serde_json::Value = serde_json::from_str(
        &stored_req.summary.execution_summary.argument_shape_json,
    )?;
    assert_eq!(
        arg_shape["intent_id"], prior.intent_id,
        "approval card for reconcile must bind prior.intent_id"
    );

    failing.approve_request(&req_id).await?;
    let continuation = failing
        .service()
        .resume_registered_for_test(&req_id)
        .await?;
    let persisted_input: serde_json::Value = serde_json::from_str(continuation.input_json())?;
    assert_eq!(
        persisted_input["intent_id"], prior.intent_id,
        "persisted normalized_input_json must bind prior.intent_id"
    );
    let reconcile_out = failing.dispatch(continuation).await?;
    assert_eq!(reconcile_out["outcome"], "service_unavailable");
    assert!(
        !failing
            .events()
            .await?
            .iter()
            .any(|event| event.event_kind == RuntimeEventKind::ProgramRunRecovered),
        "a failed/unavailable reconcile must not emit ProgramRunRecovered"
    );

    let still_blocked = failing
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(still_blocked.admission, "rejected");
    assert!(
        still_blocked
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.reconcile_required"),
        "failed reconcile must keep subsequent writes blocked: {:?}",
        still_blocked.error
    );

    // 2. Exit 8 + non-JSON stdout on a write stays `outcome_unknown` and blocks.
    let raw_unknown = build_harness(|_exe, witness| {
        if cfg!(windows) {
            let w = toml_str(&witness.to_string_lossy());
            format!("@echo off\r\necho ran >> {w}\r\necho NOT_JSON_CRASH\r\nexit /b 8\r\n")
        } else {
            let w = witness.to_string_lossy().replace('\'', "'\\''");
            format!("#!/bin/sh\necho ran >> '{w}'\necho NOT_JSON_CRASH\nexit 8\n")
        }
    })
    .await?;
    let crashed = raw_unknown
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    let crashed_out = crashed.output.expect("exit 8 non-json output");
    assert_eq!(crashed_out["outcome"], "outcome_unknown");
    assert_eq!(crashed_out["reason_code"], "program.invalid_envelope");
    assert_eq!(crashed_out["next_read"], "pipeline reconcile");

    let blocked_after_crash = raw_unknown
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(blocked_after_crash.admission, "rejected");
    assert!(
        blocked_after_crash
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.reconcile_required")
    );
    Ok(())
}

/// Real concurrent two-task test: while a spawned write is executing, a second
/// overlapping write in the same `(workspace, session, program)` is rejected
/// with `program.write_in_flight` at both admission and dispatch.
#[tokio::test]
async fn fixed_program_write_mutex_rejects_overlapping_spawned_write() -> Result<()> {
    let sleep_cmd = if cfg!(windows) {
        "%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 15\"\r\n"
    } else {
        "sleep 15\n"
    };
    let harness = build_harness(|_exe, witness| {
        go_script(witness, 0, "[]", sleep_cmd)
    })
    .await?;
    let pending_a = harness
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    let req_a = pending_a.request_id.expect("req_a approval");
    let pending_b = harness
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    let req_b = pending_b.request_id.expect("req_b approval");
    harness.approve_request(&req_a).await?;
    harness.approve_request(&req_b).await?;
    let cont_a = harness
        .service()
        .resume_registered_for_test(&req_a)
        .await?;
    let cont_b = harness
        .service()
        .resume_registered_for_test(&req_b)
        .await?;

    let registry = TurnCancellationRegistry::new(4);
    let context = registry.register(
        TurnKey {
            session_id: harness.fixture.session.session_id.0.to_string(),
            turn_id: "turn-task10-mutex".to_owned(),
        },
        harness.fixture.task.task_id.0.to_string(),
    )?;
    let token = context.cancellation_token();
    let dispatch_a = harness.dispatch_with_turn_context(cont_a, Some(&context));
    tokio::pin!(dispatch_a);

    let overlap_check = async {
        while harness.witness_lines().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        // Admission rejects overlapping write while child A is in flight.
        let overlapped_admit = harness
            .call(&["shot", "generate"], serde_json::json!({}), false)
            .await
            .expect("admit check");
        assert_eq!(overlapped_admit.admission, "rejected");
        assert!(
            overlapped_admit
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("program.write_in_flight")
        );
        // Dispatch-time TOCTOU guard also rejects pre-approved continuation B.
        let dispatch_b_err = harness
            .dispatch(cont_b)
            .await
            .expect_err("concurrent dispatch must fail with write_in_flight")
            .to_string();
        assert!(dispatch_b_err.contains("program.write_in_flight"));
        token.cancel();
    };

    tokio::select! {
        res = &mut dispatch_a => {
            panic!("first write finished before overlap check: {res:?}");
        }
        _ = overlap_check => {}
    }
    let out_a = dispatch_a.await?;
    assert_eq!(out_a["outcome"], "interrupted");
    Ok(())
}

/// P1-1 regression: `program_runs_v1.argv_json` must scrub general secrets
/// (`--token <val>`, URL userinfo, bare `sk-...` tokens) before SQLite insert.
#[tokio::test]
async fn fixed_program_ledger_argv_json_redacts_general_secrets() -> Result<()> {
    let harness = build_harness(|_exe, witness| go_script(witness, 0, "[]", "")).await?;
    let pending = harness
        .call(
            &[
                "shot",
                "generate",
                "--token",
                "arg_token_secret_99",
                "--url",
                "https://alice:topsecret_pass@api.example.com/v1",
                "sk-live-secret-9876543210",
            ],
            serde_json::json!({}),
            false,
        )
        .await?;
    let req_id = pending.request_id.expect("approval required");
    harness.approve_request(&req_id).await?;
    let cont = harness
        .service()
        .resume_registered_for_test(&req_id)
        .await?;
    harness.dispatch(cont).await?;

    let runs = harness.runs().await?;
    assert_eq!(runs.len(), 1);
    let argv_json = &runs[0].argv_json;
    assert!(!argv_json.contains("arg_token_secret_99"), "argv_json: {argv_json}");
    assert!(!argv_json.contains("topsecret_pass"), "argv_json: {argv_json}");
    assert!(!argv_json.contains("sk-live-secret-9876543210"), "argv_json: {argv_json}");
    assert!(argv_json.contains("[REDACTED]"), "argv_json: {argv_json}");
    Ok(())
}

/// M2 Task 4: a read whose redacted output exceeds the inline budget is
/// offloaded to the session-scoped artifact store, referenced from the tool
/// result and the ledger, and can be paged back through
/// `native.program.output_read` — while the plaintext secret never reaches the
/// result or the disk artifact, and another session cannot read the slices.
#[tokio::test]
async fn fixed_program_offloads_redacted_large_output_and_reads_slices() -> Result<()> {
    let harness = build_harness_offload(|_exe, witness| large_output_script(witness)).await?;
    let call = harness
        .call(&["pipeline", "status"], serde_json::json!({}), true)
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    let output = call.output.expect("offloaded read output");
    assert_eq!(output["classification"], "read");
    assert_eq!(output["outcome"], "succeeded");

    // 1. The inline result keeps only a bounded preview plus the artifact refs.
    let captured_stdout_bytes = output["stdout_bytes"]
        .as_u64()
        .expect("captured stdout_bytes");
    assert!(
        captured_stdout_bytes >= 120 * 1024,
        "the executor must capture the full offload-sized stream, got {captured_stdout_bytes} bytes"
    );
    let prefix_len = output["stdout_prefix"].as_str().map_or(0, str::len);
    assert!(
        prefix_len < 120 * 1024,
        "the inline stdout preview must stay far below the captured stream"
    );
    assert!(
        output.to_string().len() < 64 * 1024,
        "the inline tool result must stay bounded, got {} bytes",
        output.to_string().len()
    );
    assert!(
        !output.to_string().contains(PROGRESS_SENTINEL),
        "the tool result must never carry the plaintext secret"
    );
    assert_eq!(
        output["redacted_secret_count"],
        serde_json::json!(1),
        "the executor must report the redacted secret literal"
    );

    let artifacts = output["output_artifacts"].clone();
    assert!(
        artifacts.is_object(),
        "an over-budget offload must attach output_artifacts: {artifacts}"
    );
    let artifact_stdout_bytes = artifacts["stdout_bytes"]
        .as_u64()
        .expect("artifact stdout_bytes");
    assert!(
        artifact_stdout_bytes >= 120 * 1024,
        "the redacted artifact must keep the whole stream, got {artifact_stdout_bytes} bytes"
    );
    assert_eq!(
        artifacts["artifact_truncated"],
        serde_json::json!(false),
        "a 1 MiB ceiling must not truncate the 120 KiB stream"
    );
    assert_eq!(
        artifacts["redacted_secret_count"],
        serde_json::json!(1)
    );
    let run_id = output["run_id"].as_str().expect("run id").to_owned();
    assert_eq!(artifacts["artifact_id"], run_id);
    assert_eq!(
        artifacts["stdout_path"],
        serde_json::json!(format!("program-outputs/{run_id}.stdout"))
    );

    // 2. The ledger row carries the same artifact reference.
    let runs = harness.runs().await?;
    let run = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("persisted run row");
    let ledger_refs: serde_json::Value = serde_json::from_str(
        run.artifact_refs_json
            .as_deref()
            .expect("artifact_refs_json must be persisted"),
    )?;
    assert_eq!(ledger_refs, artifacts);

    // 3. The on-disk artifact holds the redacted bytes only.
    let session_dir = harness.artifact_session_dir();
    let stdout_text = std::fs::read_to_string(session_dir.join(format!("{run_id}.stdout")))?;
    let stderr_text = std::fs::read_to_string(session_dir.join(format!("{run_id}.stderr")))?;
    assert_eq!(stdout_text.len() as u64, artifact_stdout_bytes);
    assert!(
        !stdout_text.contains(PROGRESS_SENTINEL),
        "the disk artifact must never contain the plaintext secret"
    );
    assert!(
        stdout_text.contains("[REDACTED]"),
        "the disk artifact must carry the executor's redaction marker"
    );
    assert!(!stderr_text.contains(PROGRESS_SENTINEL));

    // 4. `native.program.output_read` pages the full stream back by offsets.
    let first = harness
        .read_output_slice(serde_json::json!({"run_id": run_id, "stream": "stdout"}))
        .await?;
    assert_eq!(first["contract_kind"], "program_output_slice/v1");
    assert_eq!(first["stream"], "stdout");
    assert_eq!(first["run_id"], serde_json::json!(run_id));
    assert_eq!(first["offset_bytes"], serde_json::json!(0));
    assert_eq!(first["total_bytes"].as_u64(), Some(artifact_stdout_bytes));
    assert_eq!(first["truncated"], serde_json::json!(true));
    let first_content = first["content"].as_str().expect("slice content");
    assert!(!first_content.is_empty());
    assert!(first_content.len() <= 32 * 1024, "one slice is capped at 32 KiB");

    let mut assembled = String::new();
    let mut offset = 0u64;
    loop {
        let slice = harness
            .read_output_slice(serde_json::json!({
                "run_id": run_id,
                "stream": "stdout",
                "offset_bytes": offset,
                "limit_bytes": 32 * 1024,
            }))
            .await?;
        assembled.push_str(slice["content"].as_str().unwrap_or_default());
        if slice["truncated"] != serde_json::json!(true) {
            assert_eq!(
                slice["next_offset_bytes"].as_u64(),
                Some(artifact_stdout_bytes)
            );
            break;
        }
        let next_offset = slice["next_offset_bytes"].as_u64().expect("next offset");
        assert!(next_offset > offset, "pagination must advance");
        assert!(next_offset <= artifact_stdout_bytes);
        offset = next_offset;
    }
    assert_eq!(assembled.len() as u64, artifact_stdout_bytes);
    assert!(
        assembled.contains(OFFLOAD_LARGE_OUTPUT_TAIL_MARKER),
        "paging must reach the tail of the offloaded stream"
    );
    assert!(!assembled.contains(PROGRESS_SENTINEL));
    assert!(assembled.contains("[REDACTED]"));

    // 5. `grep_pattern` reaches the same tail without paging.
    let grep = harness
        .read_output_slice(serde_json::json!({
            "run_id": run_id,
            "stream": "stdout",
            "grep_pattern": OFFLOAD_LARGE_OUTPUT_TAIL_MARKER,
        }))
        .await?;
    assert_eq!(grep["truncated"], serde_json::json!(false));
    let grep_content = grep["content"].as_str().expect("grep content");
    assert!(grep_content.contains(OFFLOAD_LARGE_OUTPUT_TAIL_MARKER));
    assert!(!grep_content.contains(PROGRESS_SENTINEL));

    // 6. Slices are strictly session/workspace scoped.
    for (workspace_id, session_id) in [
        (
            harness.fixture.session.workspace_id.clone(),
            Uuid::new_v4().to_string(),
        ),
        (
            "ws-someone-else".to_owned(),
            harness.fixture.session.session_id.0.to_string(),
        ),
    ] {
        let cross_session = harness
            .fixture
            .program_output_artifacts
            .read_slice(ReadProgramOutputSliceQuery {
                workspace_id,
                session_id,
                run_id: run_id.clone(),
                stream: zen_agent_domain::ProgramOutputStream::Stdout,
                offset_bytes: 0,
                limit_bytes: 1024,
                grep_pattern: None,
            })
            .await;
        assert!(
            cross_session.is_err(),
            "a slice read must be bound to the owning workspace and session"
        );
    }
    Ok(())
}

/// M3 Task 6 case 1: a `wait_secs` smaller than the effective timeout promotes
/// the managed write to a background `RUNNING` handle while the write scope
/// stays held, and `native.program.poll` returns the terminal
/// `fixed_program_result/v1` payload.
#[tokio::test]
async fn fixed_program_async_wait_secs_promotes_to_running_then_completes_on_poll() -> Result<()> {
    let harness = build_async_harness(|_exe, witness| {
        go_script(
            witness,
            0,
            "[{\"command\":\"anim\",\"args\":[\"pipeline\",\"reconcile\"]}]",
            sleep_three_secs_line(),
        )
    })
    .await?;
    let call = harness
        .call(
            &["shot", "generate"],
            serde_json::json!({"wait_secs": 1}),
            true,
        )
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    let output = call.output.expect("async handle output");
    assert_eq!(output["contract_kind"], "fixed_program_async_handle/v1");
    assert_eq!(output["outcome"], "running");
    assert_eq!(output["program_id"], "anim");
    assert_eq!(output["subcommand"], "shot generate");
    assert_eq!(output["classification"], "write");
    assert_eq!(output["write_in_flight"], serde_json::json!(true));
    assert_eq!(output["timeout_secs"], serde_json::json!(5));
    assert_eq!(output["wait_secs"], serde_json::json!(1));
    assert_eq!(output["next_read"], "pipeline reconcile");
    let handle_id = output["handle_id"]
        .as_str()
        .expect("handle id")
        .to_owned();
    let run_id = output["run_id"].as_str().expect("run id").to_owned();
    assert!(
        handle_id.starts_with("handle_"),
        "handle id shape: {handle_id}"
    );

    // 1. The ledger is RUNNING with the handle bound; the write scope is held.
    let runs = harness.runs().await?;
    let running = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("RUNNING run row");
    assert_eq!(running.state, ProgramRunState::Running);
    assert_eq!(running.handle_id.as_deref(), Some(handle_id.as_str()));
    assert!(
        harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the background handle must keep the write scope"
    );

    // 2. An overlapping write is rejected while the handle is live.
    let overlapping = harness
        .call(
            &["shot", "generate"],
            serde_json::json!({"wait_secs": 1}),
            false,
        )
        .await?;
    assert_eq!(overlapping.admission, "rejected");
    assert!(
        overlapping
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.write_in_flight"),
        "overlapping write reason: {:?}",
        overlapping.error
    );

    // 3. Polling returns the original terminal projection verbatim.
    let polled = harness.poll_handle(&handle_id, 10).await?;
    assert_eq!(polled["contract_kind"], "fixed_program_poll/v1");
    assert_eq!(polled["outcome"], "finished");
    assert_eq!(polled["handle_id"], serde_json::json!(handle_id));
    let result = polled.get("result").expect("terminal result").clone();
    assert_eq!(result["contract_kind"], "fixed_program_result/v1");
    assert_eq!(result["outcome"], "succeeded");
    assert_eq!(result["run_id"], serde_json::json!(run_id));
    assert_eq!(result["classification"], "write");
    assert_eq!(result["program_id"], "anim");

    // 4. The ledger closes as FINISHED/succeeded and the scope is released.
    let runs = harness.runs().await?;
    let finished = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("FINISHED run row");
    assert_eq!(finished.state, ProgramRunState::Finished);
    assert_eq!(finished.outcome, Some(ProgramOutcome::Succeeded));
    assert!(
        !harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the write scope must be released once the handle completed"
    );

    // 5. The terminal handle is a bounded tombstone: polling again replays the
    //    same terminal projection instead of losing it.
    let second = harness.poll_handle(&handle_id, 0).await?;
    assert_eq!(second["contract_kind"], "fixed_program_poll/v1");
    assert_eq!(second["outcome"], "finished");
    assert_eq!(second["handle_id"], serde_json::json!(handle_id));
    assert_eq!(second["result"], result);
    Ok(())
}

/// M3 Task 6 case 2: `native.program.cancel` triggers the graceful two-phase
/// interrupt, closes the ledger as `FINISHED / interrupted`, and releases the
/// write scope.
#[tokio::test]
async fn fixed_program_async_cancel_sends_graceful_interrupt_and_marks_interrupted() -> Result<()> {
    let harness = build_async_harness(|_exe, witness| go_script(witness, 0, "[]", hang_line()))
        .await?;
    let call = harness
        .call(
            &["shot", "generate"],
            serde_json::json!({"wait_secs": 1}),
            true,
        )
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    let output = call.output.expect("async handle output");
    assert_eq!(output["outcome"], "running");
    let handle_id = output["handle_id"]
        .as_str()
        .expect("handle id")
        .to_owned();
    let run_id = output["run_id"].as_str().expect("run id").to_owned();
    assert!(
        harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the background handle must keep the write scope"
    );

    let cancelled = harness.cancel_handle(&handle_id).await?;
    assert_eq!(cancelled["contract_kind"], "fixed_program_cancel/v1");
    assert_eq!(cancelled["outcome"], "interrupted");
    assert_eq!(cancelled["handle_id"], serde_json::json!(handle_id));

    let runs = harness.runs().await?;
    let interrupted = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("interrupted run row");
    assert_eq!(interrupted.state, ProgramRunState::Finished);
    assert_eq!(interrupted.outcome, Some(ProgramOutcome::Interrupted));
    assert!(
        !harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "a cancelled handle must release the write scope"
    );

    // Repeating the cancel reports the same terminal truth (the run really is
    // interrupted); it never flips to a false "already_finished".
    let again = harness.cancel_handle(&handle_id).await?;
    assert_eq!(again["contract_kind"], "fixed_program_cancel/v1");
    assert_eq!(again["outcome"], "interrupted");
    Ok(())
}

/// Team risk policy used to prove `native.program.poll`/`cancel` fail closed in
/// the team edition. Mirrors `packaging/policies/team-risk-policy.toml`.
const TEAM_RISK_POLICY: &str = r#"
schema_revision = 1

[risk]
read_workspace = "allow"
write_workspace = "allow"
execute_process = "approve_session"
external_mutation = "approve_once"
sensitive_shared = "approve_maintainer"
"#;

/// M3 Task 6 case 3: the async control tools are invisible without an
/// `async_allowed` program, denied by the team policy, blocked by Plan Mode, and
/// sandbox-only in the personal edition.
#[tokio::test]
async fn fixed_program_async_tools_hidden_when_no_program_allows_async_and_denied_in_team(
) -> Result<()> {
    let sync_harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let names = sync_harness.registered_tool_names().await?;
    assert!(
        names.iter().any(|name| name == "native.program.run"),
        "the base program tool must stay registered: {names:?}"
    );
    assert!(
        !names.iter().any(|name| name == "native.program.poll"),
        "poll must stay hidden when no program allows async: {names:?}"
    );
    assert!(
        !names.iter().any(|name| name == "native.program.cancel"),
        "cancel must stay hidden when no program allows async: {names:?}"
    );

    let async_harness = build_async_harness(|_exe, witness| default_script(witness)).await?;
    let tools = async_harness
        .service()
        .list_registered_tools(ToolSpecQuery::all())
        .await?;
    let poll = tools
        .iter()
        .find(|tool| tool.name == "native.program.poll")
        .expect("native.program.poll registration");
    assert_eq!(poll.permission_level, ToolPermissionLevel::Read);
    assert_eq!(poll.toolset, "program");
    assert_eq!(poll.max_result_bytes, Some(64 * 1024));
    let cancel = tools
        .iter()
        .find(|tool| tool.name == "native.program.cancel")
        .expect("native.program.cancel registration");
    assert_eq!(cancel.permission_level, ToolPermissionLevel::Execute);
    assert_eq!(cancel.toolset, "program");

    // Team edition denies both managed-async control tools outright.
    let team_tools = vec![poll.clone(), cancel.clone()];
    let team_policy = TomlRiskPolicyEvaluator::from_toml(TEAM_RISK_POLICY, &team_tools)?;
    for tool in &team_tools {
        let decision = team_policy
            .evaluate_tool_request(
                ToolPolicyRequest::test_tool(&tool.name).with_registered_tool(tool),
            )
            .await?;
        assert_eq!(
            decision.outcome,
            PolicyDecisionOutcome::Deny,
            "the team policy must deny {}",
            tool.name
        );
        assert_eq!(decision.reason, "program.team_edition_denied");
    }

    // Plan Mode blocks both, including the read-only poll.
    assert!(!crate::app::tool_hooks::is_plan_mode_allowed_tool(
        "native.program.poll",
        &ToolPermissionLevel::Read
    ));
    assert!(!crate::app::tool_hooks::is_plan_mode_allowed_tool(
        "native.program.cancel",
        &ToolPermissionLevel::Execute
    ));

    // Personal edition: poll is a read-only sandbox operation and cancel is a
    // workspace-shell operation, so neither adds an approval prompt.
    let personal = StaticPersonalPolicyEvaluator::new();
    let poll_decision = personal
        .evaluate_tool_request(ToolPolicyRequest::test_tool("native.program.poll"))
        .await?;
    assert_eq!(poll_decision.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(poll_decision.sandbox_profile_name, "WORKSPACE_READ");
    let cancel_decision = personal
        .evaluate_tool_request(ToolPolicyRequest::test_tool("native.program.cancel"))
        .await?;
    assert_eq!(cancel_decision.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(cancel_decision.sandbox_profile_name, "WORKSPACE_SHELL");
    Ok(())
}

/// M3 Task 6 guard rails: an over-timeout `wait_secs` is rejected during
/// admission, and a program that did not opt into async promotion ignores a
/// smaller wait budget and keeps the v0.30.1 blocking contract.
#[tokio::test]
async fn fixed_program_async_wait_secs_validation_and_non_async_blocking_are_preserved(
) -> Result<()> {
    let async_harness = build_async_harness(|_exe, witness| default_script(witness)).await?;
    let rejected = async_harness
        .call(
            &["shot", "generate"],
            serde_json::json!({"wait_secs": 6}),
            false,
        )
        .await?;
    assert_eq!(rejected.admission, "rejected");
    assert!(
        rejected
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.timeout_invalid"),
        "a wait budget above the effective timeout must be rejected: {:?}",
        rejected.error
    );

    // No async_allowed => a smaller wait budget can never promote the run.
    let sync_harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let blocked = sync_harness
        .call(
            &["pipeline", "status"],
            serde_json::json!({"wait_secs": 1}),
            true,
        )
        .await?;
    assert!(blocked.error.is_none(), "{:?}", blocked.error);
    let output = blocked.output.expect("synchronous read output");
    assert_eq!(output["contract_kind"], "fixed_program_result/v1");
    assert_eq!(output["outcome"], "succeeded");
    assert!(
        output.get("handle_id").is_none(),
        "a non-async program must never hand back a background handle: {output:?}"
    );
    Ok(())
}
