use super::*;

/// A full valid G2 grant for the fixture session, optionally drifted by the
/// caller to exercise one ineligibility dimension at a time.
fn eligible_trust_grant_with(
    session: &SessionRecord,
    mutate: impl FnOnce(&mut TrustedSessionProgramGrant),
) -> TrustedSessionProgramGrant {
    let mut grant = TrustedSessionProgramGrant {
        trust_id: "trust-m4-test".to_owned(),
        workspace_id: session.workspace_id.clone(),
        session_id: session.session_id.0.to_string(),
        runtime_epoch: TRUST_RUNTIME_EPOCH.to_owned(),
        trust_policy_revision: TRUST_POLICY_REVISION.to_owned(),
        trusted_workspace: true,
        local_operator_confirmed: true,
        revoked: false,
        expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
    };
    mutate(&mut grant);
    grant
}

fn eligible_trust_grant(session: &SessionRecord) -> TrustedSessionProgramGrant {
    eligible_trust_grant_with(session, |_| {})
}

async fn auto_approved_events(harness: &Harness) -> Result<Vec<RuntimeEventRecord>> {
    Ok(harness
        .events()
        .await?
        .into_iter()
        .filter(|event| event.event_kind == RuntimeEventKind::ApprovalTrustAutoApproved)
        .collect())
}

/// Asserts a call took the manual `Once` path: it waits for an approval card,
/// emits no trust audit event, and never spawns the child.
async fn assert_manual_waiting(harness: &Harness, call: &CallResult, label: &str) -> Result<()> {
    assert_eq!(
        call.admission, "waiting",
        "{label}: must fall back to manual approval"
    );
    assert!(
        call.request_id.is_some(),
        "{label}: manual approval must surface a request id"
    );
    assert!(
        auto_approved_events(harness).await?.is_empty(),
        "{label}: must not emit approval.trust.auto_approved"
    );
    assert!(
        harness.witness_lines().is_empty(),
        "{label}: no child may be spawned without a human decision"
    );
    Ok(())
}

/// M4 Task 7 case 1: an eligible `read` under an active, healthy
/// `trusted_session` grant skips the first-class human prompt, but still goes
/// through a real `ApprovalRequest` recorded as an approved `Once` decision and
/// emits the binding-preserving `approval.trust.auto_approved` audit event.
#[tokio::test]
async fn trusted_session_auto_approves_eligible_read_with_once_record_and_audit() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_harness(
        |_exe, witness| {
            go_script(
                witness,
                0,
                "[{\"command\":\"anim\",\"args\":[\"pipeline\",\"reconcile\"]}]",
                "",
            )
        },
        true,
        trust.clone(),
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let call = harness
        .call(
            &["doctor", &format!("--note={TRUST_ARGV_SENTINEL}")],
            serde_json::json!({}),
            false,
        )
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    assert_ne!(
        call.admission, "waiting",
        "an eligible trusted_session read must not wait for a human prompt"
    );
    assert!(
        call.request_id.is_none(),
        "auto approval must not surface a manual request id"
    );
    let output = call.output.expect("trusted read output");
    assert_eq!(output["contract_kind"], "fixed_program_result/v1");
    assert_eq!(output["outcome"], "succeeded");
    assert_eq!(output["classification"], "read");
    assert!(
        harness
            .witness_lines()
            .iter()
            .any(|line| line.trim() == "doctor"),
        "the trusted read must actually reach the child: {:?}",
        harness.witness_lines()
    );

    // 1. Exactly one audit event carrying the full trust binding.
    let events = auto_approved_events(&harness).await?;
    assert_eq!(
        events.len(),
        1,
        "exactly one approval.trust.auto_approved event is expected"
    );
    let payload: serde_json::Value = serde_json::from_str(&events[0].payload_json)?;
    for field in [
        "trust_id",
        "program_registry_digest",
        "executable_sha256",
        "trust_policy_revision",
        "runtime_epoch",
        "intent_id",
        "run_approval_digest",
        "program_id",
        "subcommand",
        "classification",
        "workspace_id",
        "session_id",
    ] {
        assert!(
            payload.get(field).is_some(),
            "audit payload must bind `{field}`: {payload}"
        );
    }
    assert_eq!(payload["trust_id"], "trust-m4-test");
    assert_eq!(payload["runtime_epoch"], TRUST_RUNTIME_EPOCH);
    assert_eq!(payload["trust_policy_revision"], TRUST_POLICY_REVISION);
    assert_eq!(payload["program_id"], "anim");
    assert_eq!(payload["subcommand"], "doctor");
    assert_eq!(payload["classification"], "read");
    // P2-1: the audit payload names its source, the exact scoped tool, the
    // sorted risk set, and the execution identity it binds.
    assert_eq!(payload["source"], "trusted_session");
    assert_eq!(payload["tool"], "native.program.run:anim:read");
    assert_eq!(
        payload["risk_classes"],
        serde_json::json!(["read", "process_execute"]),
        "risk classes must be a deterministic sorted array: {payload}"
    );
    assert!(
        !payload["execution_id"]
            .as_str()
            .unwrap_or_default()
            .is_empty(),
        "the audit payload must bind the execution identity: {payload}"
    );
    assert_eq!(
        payload["workspace_id"],
        harness.fixture.session.workspace_id.as_str()
    );
    assert_eq!(
        payload["session_id"],
        harness.fixture.session.session_id.0.to_string().as_str()
    );
    // 2. The audit event never carries argv, secrets, or output.
    for forbidden in [
        TRUST_ARGV_SENTINEL,
        PROGRESS_SENTINEL,
        "ANIM_TOKEN",
        "--json",
        "\"argv\"",
    ] {
        assert!(
            !events[0].payload_json.contains(forbidden),
            "audit payload must not contain `{forbidden}`: {}",
            events[0].payload_json
        );
    }

    // 3. The auto approval is a real authority record, decided Once (never a
    //    reusable Session grant) and bound to the local-interactive origin.
    let request_id = payload["request_id"]
        .as_str()
        .expect("audit payload binds the approval request id");
    let record = harness
        .fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            request_id,
        )?)
        .await?
        .expect("the auto-approved scoped request must exist");
    assert!(
        matches!(
            record.state,
            ApprovalRequestLifecycle::Approved | ApprovalRequestLifecycle::Consumed
        ),
        "the trusted request must be approved (dispatch consumes Once): {:?}",
        record.state
    );
    assert_eq!(
        record.effective_scope,
        Some(ApprovalScope::Once),
        "trusted_session must approve with Once, never a reusable Session grant"
    );
    assert_eq!(record.origin, ExecutionOrigin::LocalInteractive);
    assert_eq!(
        payload["execution_id"],
        record.requested_execution_id.to_string(),
        "the audit execution id must equal the approved request's execution id"
    );
    assert!(
        record.tool_name.ends_with(":read"),
        "only read subcommands are auto-approved: {}",
        record.tool_name
    );
    assert!(
        record
            .decision_note
            .as_deref()
            .unwrap_or_default()
            .contains("trusted_session"),
        "the approval note must record the trusted_session origin: {:?}",
        record.decision_note
    );
    // 4. The typed trust binding is persisted on the authority record, not just
    //    embedded in the free-form decision note.
    let binding = record
        .trust_binding
        .as_ref()
        .expect("the auto-approved record must persist a typed trust binding");
    assert_eq!(binding.trust_id, "trust-m4-test");
    assert_eq!(binding.runtime_epoch, TRUST_RUNTIME_EPOCH);
    assert_eq!(binding.trust_policy_revision, TRUST_POLICY_REVISION);
    assert_eq!(
        binding.program_registry_digest,
        harness.fixture.registry_digest
    );
    let registration = harness
        .fixture
        .program_registry
        .inner
        .read()
        .await
        .programs
        .get("anim")
        .expect("anim registration")
        .clone();
    assert_eq!(binding.executable_sha256, registration.executable_sha256);
    assert_eq!(
        binding.run_approval_digest.as_str(),
        payload["run_approval_digest"]
            .as_str()
            .expect("audit payload carries the run approval digest")
    );
    assert_eq!(trust.calls(), 2, "the gate must resolve the grant twice");
    Ok(())
}

/// M4 review P1-4: the gate re-resolves and re-validates the grant with a fresh
/// clock immediately before the authority decision, so a grant that disappears
/// or is revoked between the pre-check and the decision cannot auto-approve.
#[tokio::test]
async fn trusted_session_revalidates_the_grant_before_deciding() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness =
        build_trust_harness(|_exe, witness| default_script(witness), true, trust.clone()).await?;
    let session = harness.fixture.session.clone();

    // 1. The grant vanished between the two lookups: manual fallback.
    let first_valid = eligible_trust_grant(&session);
    trust.queue_responses(vec![
        TrustPortResponse::Grant(first_valid),
        TrustPortResponse::None,
    ]);
    let vanished = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert!(
        vanished.error.is_none(),
        "a failed re-validation must fall back, not fail the call: {:?}",
        vanished.error
    );
    assert_eq!(vanished.admission, "waiting");
    assert_eq!(trust.calls(), 2, "the gate must resolve the grant twice");
    let request_id = vanished.request_id.expect("manual fallback request id");
    let record = harness
        .fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            &request_id,
        )?)
        .await?
        .expect("fallback request");
    assert_eq!(record.state, ApprovalRequestLifecycle::Pending);
    assert!(record.trust_binding.is_none());
    assert!(harness.witness_lines().is_empty());
    assert!(harness.runs().await?.is_empty());
    assert!(
        auto_approved_events(&harness).await?.is_empty(),
        "a grant that fails re-validation must produce no auto-approval audit"
    );

    // 2. The grant is revoked between the two lookups: manual fallback.
    let second_valid = eligible_trust_grant(&session);
    let revoked = eligible_trust_grant_with(&session, |grant| grant.revoked = true);
    trust.queue_responses(vec![
        TrustPortResponse::Grant(second_valid),
        TrustPortResponse::Grant(revoked),
    ]);
    let revoked_race = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert!(revoked_race.error.is_none(), "{:?}", revoked_race.error);
    assert_eq!(revoked_race.admission, "waiting");
    assert_eq!(trust.calls(), 4);
    assert!(harness.witness_lines().is_empty());
    assert!(harness.runs().await?.is_empty());
    assert!(auto_approved_events(&harness).await?.is_empty());
    Ok(())
}

/// A human `Once` approval must never fabricate a trust binding; the new column
/// stays NULL for every non-trust decision.
#[tokio::test]
async fn human_approval_leaves_the_persisted_trust_binding_null() -> Result<()> {
    let harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let call = harness
        .call(&["doctor"], serde_json::json!({}), true)
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    assert_eq!(call.admission, "approved");
    let request_id = call.request_id.expect("manual approval request id");
    let record = harness
        .fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            &request_id,
        )?)
        .await?
        .expect("the manually approved request must exist");
    assert!(
        record.trust_binding.is_none(),
        "a human decision must leave trust_binding NULL: {:?}",
        record.trust_binding
    );
    Ok(())
}

/// M4 Task 7 case 2: every non-qualifying dimension falls back to manual `Once`
/// approval and never records a trust auto-approval.
#[tokio::test]
async fn trusted_session_never_bypasses_write_acp_ineligible_revoked_expired_or_stale_epoch(
) -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness =
        build_trust_harness(|_exe, witness| default_script(witness), true, trust.clone()).await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    // 1. `write` is never auto-approved, even under a fully active trust, and
    //    never even consults the trust store.
    let write = harness
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &write, "write").await?;
    assert_eq!(
        trust.calls(),
        0,
        "a write must not query the trusted_session trust store at all"
    );

    // 2. A registration that did not opt into the G2 gate is built as its own
    //    snapshot, so its registry digest stays consistent with its contents.
    let ineligible_trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let ineligible_harness = build_trust_harness(
        |_exe, witness| default_script(witness),
        false,
        ineligible_trust.clone(),
    )
    .await?;
    ineligible_trust.set_grant(Some(eligible_trust_grant(
        &ineligible_harness.fixture.session,
    )));
    let ineligible = ineligible_harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(
        &ineligible_harness,
        &ineligible,
        "trusted_session_eligible=false",
    )
    .await?;

    // 3. Revoked grant.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.revoked = true,
    )));
    let revoked = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &revoked, "revoked grant").await?;

    // 4. Expired grant, including the exact `now == expires_at` boundary.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.expires_at = OffsetDateTime::now_utc(),
    )));
    let expired_now = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &expired_now, "expires_at == now").await?;
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.expires_at = OffsetDateTime::now_utc() - time::Duration::seconds(1),
    )));
    let expired = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &expired, "expired grant").await?;

    // 5. Service-restart staleness: an epoch minted by another process instance.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.runtime_epoch = "epoch-from-another-service-instance".to_owned(),
    )));
    let stale_epoch = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &stale_epoch, "stale runtime_epoch").await?;

    // 6. Policy-config staleness: a revision this process did not compute.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.trust_policy_revision = "trust-policy-from-another-config".to_owned(),
    )));
    let stale_revision = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &stale_revision, "stale trust_policy_revision").await?;

    // 7. Runtime-profile conditions.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.trusted_workspace = false,
    )));
    let untrusted_workspace = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &untrusted_workspace, "untrusted workspace").await?;
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.local_operator_confirmed = false,
    )));
    let unconfirmed = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &unconfirmed, "operator unconfirmed").await?;

    // 8. Grant/target mismatch (`covers_target`): another workspace and session.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| {
            grant.workspace_id = "ws-other".to_owned();
            grant.session_id = "00000000-0000-4000-8000-000000000000".to_owned();
        },
    )));
    let cross_session = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &cross_session, "cross-session grant").await?;

    // 9. Trust-store outage fails closed into the manual path.
    trust.set_error("trust.store_unavailable (test)");
    let store_error = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &store_error, "trust store error").await?;
    trust.clear_error();

    // 10. ACP ingress never qualifies, even with a grant that claims
    //     local-interactive health. Restricting the session is one-way, so this
    //     runs last.
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));
    harness
        .fixture
        .store
        .restrict_session_ingress(
            &harness.fixture.session.session_id,
            Some(ExecutionOrigin::Acp),
        )
        .await?;
    let acp = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &acp, "ACP origin").await?;

    Ok(())
}

/// M4 Task 7 / M3 interaction: a trusted `read` promoted to a background handle
/// still goes through the same G2 gate at admission, and the async promotion
/// happens only after the real `Once` approval is recorded.
#[tokio::test]
async fn trusted_session_auto_approves_read_before_async_promotion() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_async_harness(
        |_exe, witness| go_script(witness, 0, "[]", sleep_three_secs_line()),
        true,
        trust.clone(),
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let call = harness
        .call(
            &["pipeline", "status"],
            serde_json::json!({"wait_secs": 1}),
            false,
        )
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    assert_ne!(call.admission, "waiting");
    assert!(call.request_id.is_none());
    let output = call.output.expect("trusted async read handle");
    assert_eq!(output["contract_kind"], "fixed_program_async_handle/v1");
    assert_eq!(output["outcome"], "running");
    assert_eq!(output["classification"], "read");
    let handle_id = output["handle_id"].as_str().expect("handle id").to_owned();
    assert_eq!(
        auto_approved_events(&harness).await?.len(),
        1,
        "the trusted read must be audited exactly once before promotion"
    );

    let polled = harness.poll_handle(&handle_id, 10).await?;
    assert_eq!(polled["contract_kind"], "fixed_program_poll/v1");
    assert_eq!(polled["outcome"], "finished");
    assert_eq!(polled["result"]["outcome"], "succeeded");
    Ok(())
}

/// M4 final review P1-1/P1-2: an audit append failure after the authority
/// transition must end in an explicit rejection (never WAITING_APPROVAL on a
/// withdrawn request), with the request made non-resumable.
#[tokio::test]
async fn trusted_session_fails_closed_when_audit_append_fails() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness =
        build_trust_harness(|_exe, witness| default_script(witness), true, trust.clone()).await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let journal = Arc::new(FailingAutoApprovalJournal::new(
        harness.service().deps.journal.clone(),
    ));
    let service = harness.service().with_journal_for_test(journal.clone());
    let task = harness.new_task().await?;
    let prompt = ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
        provider_tool_call_id: Some("call-audit-fail".to_owned()),
    };
    let error = service
        .admit_fixed_program(
            &harness.fixture.session,
            &task,
            &prompt,
            "tool_prompt",
            "FIXED_PROGRAM",
            1,
        )
        .await
        .err()
        .expect("a failed audit append must reject the call, not return a waiting card");
    assert_eq!(
        error.to_string(),
        "approval.trust.audit_unavailable",
        "the rejection must name the audit failure"
    );
    assert_eq!(
        journal.attempts(),
        1,
        "the gate must attempt the audit append after approving"
    );
    assert!(
        harness.witness_lines().is_empty(),
        "no child may be spawned when the audit append fails"
    );
    assert!(
        harness.runs().await?.is_empty(),
        "no program.run.started ledger row may be created"
    );
    assert!(
        auto_approved_events(&harness).await?.is_empty(),
        "the failed audit append must leave no audit event"
    );

    // A real rejection, not a waiting task: the task never enters
    // WAITING_APPROVAL for a request that can no longer be approved.
    let task_after = harness
        .fixture
        .store
        .get_task(&task.task_id)
        .await?
        .expect("task row");
    assert_ne!(
        task_after.lifecycle_state,
        TaskLifecycleState::WaitingApproval,
        "a withdrawn auto-approval must not park the task in WAITING_APPROVAL"
    );

    // The approval is retracted: `Stale` plus a retired continuation means the
    // un-audited authority can never be executed or resumed.
    let record = harness
        .fixture
        .authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .expect("the withdrawn request must still be visible");
    assert_eq!(
        record.state,
        ApprovalRequestLifecycle::Stale,
        "an un-audited auto-approval must be withdrawn"
    );
    let resume = service
        .resume_registered_for_test(&record.request_id.to_string())
        .await;
    assert!(
        resume.is_err(),
        "a withdrawn auto-approval must not hand out a continuation"
    );

    // A late manual approve is idempotently resolved, never a conflict loop.
    assert_manual_retry_is_not_a_conflict(&harness, &record).await?;
    Ok(())
}

/// M4 final review P1-3: a decision failure leaves the request pending for a
/// human and must neither emit the trust audit event nor hard-fail the tool call.
#[tokio::test]
async fn trusted_session_decide_failure_falls_back_without_audit() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_harness_with_fault(
        |_exe, witness| default_script(witness),
        true,
        trust.clone(),
        ScopedApprovalHandoffTestFault::DecideFails,
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let call = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert!(
        call.error.is_none(),
        "a failed auto-approval must fall back, not fail the call: {:?}",
        call.error
    );
    assert_eq!(call.admission, "waiting");
    let request_id = call.request_id.expect("manual fallback request id");
    assert!(harness.witness_lines().is_empty());
    assert!(harness.runs().await?.is_empty());
    assert!(
        auto_approved_events(&harness).await?.is_empty(),
        "no approval happened, so no auto-approval audit may exist"
    );

    let record = harness
        .fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            &request_id,
        )?)
        .await?
        .expect("the fallback request must exist");
    assert_eq!(record.state, ApprovalRequestLifecycle::Pending);
    assert!(record.trust_binding.is_none());
    Ok(())
}

/// M4 final review P1-1: a resume failure after the decision is retracted and
/// ends in an explicit rejection; the audit event records the real approval that
/// was then withdrawn, and no waiting card is offered for a stale request.
#[tokio::test]
async fn trusted_session_resume_failure_retracts_the_approval_without_execution() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_harness_with_fault(
        |_exe, witness| default_script(witness),
        true,
        trust.clone(),
        ScopedApprovalHandoffTestFault::ResumeFails,
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let task = harness.new_task().await?;
    let prompt = ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
        provider_tool_call_id: Some("call-resume-fail".to_owned()),
    };
    let error = harness
        .service()
        .admit_fixed_program(
            &harness.fixture.session,
            &task,
            &prompt,
            "tool_prompt",
            "FIXED_PROGRAM",
            1,
        )
        .await
        .err()
        .expect("a failed resume must reject the call, not return a waiting card");
    assert_eq!(
        error.to_string(),
        "approval.trust.continuation_unavailable",
        "the rejection must name the continuation failure"
    );
    assert!(harness.witness_lines().is_empty());
    assert!(harness.runs().await?.is_empty());
    assert_eq!(
        auto_approved_events(&harness).await?.len(),
        1,
        "the authority decision did happen, so its audit event is truthful"
    );
    let task_after = harness
        .fixture
        .store
        .get_task(&task.task_id)
        .await?
        .expect("task row");
    assert_ne!(
        task_after.lifecycle_state,
        TaskLifecycleState::WaitingApproval,
        "a withdrawn auto-approval must not park the task in WAITING_APPROVAL"
    );

    let record = harness
        .fixture
        .authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .expect("the withdrawn request must exist");
    assert_eq!(
        record.state,
        ApprovalRequestLifecycle::Stale,
        "a continuation that could not be issued must be withdrawn"
    );
    assert!(
        record.trust_binding.is_some(),
        "the persisted binding records the (retracted) trusted decision"
    );
    assert!(
        harness
            .service()
            .resume_registered_for_test(&record.request_id.to_string())
            .await
            .is_err(),
        "a withdrawn continuation must not be resumable"
    );
    assert_manual_retry_is_not_a_conflict(&harness, &record).await?;
    Ok(())
}

/// M4 final review P1-2(b): even when the withdrawal's state transition fails,
/// the continuation is retired so no continuation can be handed out; the call
/// still ends in an explicit rejection.
#[tokio::test]
async fn trusted_session_withdraw_failure_never_yields_a_resumable_continuation() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_harness_with_fault(
        |_exe, witness| default_script(witness),
        true,
        trust.clone(),
        ScopedApprovalHandoffTestFault::WithdrawTransitionFails,
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let journal = Arc::new(FailingAutoApprovalJournal::new(
        harness.service().deps.journal.clone(),
    ));
    let service = harness.service().with_journal_for_test(journal.clone());
    let task = harness.new_task().await?;
    let prompt = ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
        provider_tool_call_id: Some("call-withdraw-fail".to_owned()),
    };
    let error = service
        .admit_fixed_program(
            &harness.fixture.session,
            &task,
            &prompt,
            "tool_prompt",
            "FIXED_PROGRAM",
            1,
        )
        .await
        .err()
        .expect("a failed withdrawal must still reject the call");
    assert_eq!(error.to_string(), "approval.trust.audit_unavailable");
    assert!(
        harness.witness_lines().is_empty(),
        "no child may be spawned"
    );
    assert!(harness.runs().await?.is_empty());

    let record = harness
        .fixture
        .authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .expect("the request must exist");
    // The injected transition failure leaves the state unchanged...
    assert_eq!(record.state, ApprovalRequestLifecycle::Approved);
    // ...but the retired continuation makes it non-resumable anyway.
    assert!(
        service
            .resume_registered_for_test(&record.request_id.to_string())
            .await
            .is_err(),
        "a failed withdrawal must still retire the continuation"
    );
    Ok(())
}

/// A late manual approve of a withdrawn trust request must resolve
/// idempotently (`AlreadyResolved`), never surface `approval.request.conflict`.
async fn assert_manual_retry_is_not_a_conflict(
    harness: &Harness,
    record: &zen_agent_domain::ScopedApprovalRequestRecord,
) -> Result<()> {
    let outcome = harness
        .fixture
        .authority
        .decide_scoped_request(DecideScopedApprovalCommand {
            trusted_actor: None,
            request_id: record.request_id.clone(),
            expected_updated_at: record.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: "owner".to_owned(),
            note: "manual retry after trust fallback".to_owned(),
            trust_binding: None,
            ttl_policy: ApprovalTtlPolicy::new(600, 3600, 3600)?,
            now: OffsetDateTime::now_utc(),
        })
        .await?;
    assert!(
        matches!(
            outcome,
            zen_agent_ports::DecideScopedApprovalOutcome::AlreadyResolved(_)
        ),
        "a late approve must be AlreadyResolved, not a conflict: {outcome:?}"
    );
    Ok(())
}

/// Journal wrapper that fails only the trust audit append, so the fail-closed
/// path can be observed while the rest of the runtime keeps working.
struct FailingAutoApprovalJournal {
    inner: Arc<dyn RuntimeEventJournal>,
    attempts: AtomicUsize,
}

impl FailingAutoApprovalJournal {
    fn new(inner: Arc<dyn RuntimeEventJournal>) -> Self {
        Self {
            inner,
            attempts: AtomicUsize::new(0),
        }
    }

    fn attempts(&self) -> usize {
        self.attempts.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl RuntimeEventJournal for FailingAutoApprovalJournal {
    async fn archivist_latest_sequence(
        &self,
        session_id: &zen_agent_domain::SessionId,
    ) -> Result<i64> {
        self.inner.archivist_latest_sequence(session_id).await
    }

    async fn archivist_metrics(
        &self,
        session_id: &zen_agent_domain::SessionId,
        after: i64,
        through: i64,
    ) -> Result<zen_agent_domain::MemoryArchivistWindowMetrics> {
        self.inner
            .archivist_metrics(session_id, after, through)
            .await
    }

    async fn archivist_page(
        &self,
        session_id: &zen_agent_domain::SessionId,
        after: i64,
        through: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner
            .archivist_page(session_id, after, through, limit)
            .await
    }

    async fn archivist_verdicts(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task_ids: &[String],
        through: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner
            .archivist_verdicts(session_id, task_ids, through)
            .await
    }

    async fn append(
        &self,
        session_id: &zen_agent_domain::SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<RuntimeEventRecord> {
        if event_kind == RuntimeEventKind::ApprovalTrustAutoApproved {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            anyhow::bail!("journal.append.audit_unavailable (test)");
        }
        self.inner
            .append(session_id, next_sequence_no, event_kind, payload_json)
            .await
    }

    async fn list(
        &self,
        session_id: &zen_agent_domain::SessionId,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner.list(session_id).await
    }
}

/// M3 review P2-8: `native.program.poll`/`cancel` repeat the managed-program
/// execution-time guards, so naming them directly (bypassing catalog
/// visibility) is still denied in the team edition and for a non-local origin.
#[tokio::test]
async fn fixed_program_async_controls_enforce_team_and_origin_guards_at_dispatch(
) -> Result<()> {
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
    let handle_id = output["handle_id"]
        .as_str()
        .expect("handle id")
        .to_owned();
    let run_id = output["run_id"].as_str().expect("run id").to_owned();
    let poll_input = serde_json::json!({"handle_id": handle_id}).to_string();

    // 1. Team edition: a direct by-name dispatch is rejected before the pool.
    let team_service = harness.service().clone().with_team_enforced_for_test(true);
    let poll_error = team_service
        .execute_program_poll_for_test(&harness.fixture.session, &poll_input)
        .await
        .expect_err("the team edition must deny native.program.poll");
    assert!(
        poll_error.to_string().contains("program.team_edition_denied"),
        "team poll reason: {poll_error}"
    );
    let cancel_error = team_service
        .execute_program_cancel_for_test(&harness.fixture.session, &poll_input)
        .await
        .expect_err("the team edition must deny native.program.cancel");
    assert!(
        cancel_error.to_string().contains("program.team_edition_denied"),
        "team cancel reason: {cancel_error}"
    );

    // 2. Non-local origin: denied even on the personal service.
    harness
        .fixture
        .store
        .restrict_session_ingress(
            &harness.fixture.session.session_id,
            Some(ExecutionOrigin::RemoteHttp),
        )
        .await?;
    let poll_error = harness
        .service()
        .execute_program_poll_for_test(&harness.fixture.session, &poll_input)
        .await
        .expect_err("a non-local origin must deny native.program.poll");
    assert!(
        poll_error.to_string().contains("program.origin_denied"),
        "origin poll reason: {poll_error}"
    );
    let cancel_error = harness
        .service()
        .execute_program_cancel_for_test(&harness.fixture.session, &poll_input)
        .await
        .expect_err("a non-local origin must deny native.program.cancel");
    assert!(
        cancel_error.to_string().contains("program.origin_denied"),
        "origin cancel reason: {cancel_error}"
    );
    let output_read_input = serde_json::json!({
        "run_id": run_id,
        "stream": "stdout",
        "offset_bytes": 0,
        "limit_bytes": 1024
    })
    .to_string();
    let output_read_error = harness
        .service()
        .execute_program_output_read(&harness.fixture.session, &output_read_input)
        .await
        .expect_err("a non-local origin must deny native.program.output_read");
    assert!(
        output_read_error.to_string().contains("program.origin_denied"),
        "origin output_read reason: {output_read_error}"
    );

    // 3. Interrupting the session still drains the live handle and releases the
    //    write scope even though the control tools are now denied.
    harness
        .architecture
        .session_service()
        .interrupt_session(harness.fixture.session.session_id.0.to_string())
        .await?;
    assert!(
        !harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the session drain must release the write scope of a live handle"
    );
    let runs = harness.runs().await?;
    let run = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("drained run row");
    assert_eq!(run.state, ProgramRunState::Finished);
    assert_eq!(
        run.outcome,
        Some(ProgramOutcome::Interrupted),
        "a session drain interrupts the live managed run"
    );
    Ok(())
}
