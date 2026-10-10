//! Explicit development gate: real gRPC, scoped authority, coordinator, Docker
//! and the static Linux worker. Default Cargo runs must not count this as PASS.
#[path = "support/readonly_git_live_support.rs"]
mod support;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use support::*;
use zen_agent_client::{
    respond_approval_scoped, start_session_in_directory, submit_prompt, ApprovalScopeSnapshot,
    ScopedApprovalResponseRequest,
};
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient,
    session_control_client::SessionControlClient, CancelTurnRequest, GetSessionDiagnosticsRequest,
};

const CASES: &[&str] = &[
    "status",
    "log",
    "diff_working",
    "diff_staged",
    "show_path",
    "show_commit_filtered",
    "output_budget",
    "input_budget",
    "snapshot_budget",
    "sensitive_path",
    "source_changed",
    "snapshot_changed",
    "workspace_isolation",
    "denied_no_activation",
    "preaudit_no_activation",
    "breaker_closed_admission",
    "cancel",
    "timeout",
    "missing_runtime_hidden",
    "host_unchanged",
    "cleanup",
];

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires verified local Docker, immutable image and two sealed static Linux bundles"]
async fn readonly_git_product_live() -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_ansi(false)
        .try_init();
    let control = LiveControl::from_env()?;
    let root = PathBuf::from(env("ZEN_AGENT_GIT_LIVE_ROOT")?);
    ensure!(root.is_absolute() && root.is_dir(), "BLOCKED:live_root");
    let bundle = PathBuf::from(env("ZEN_AGENT_GIT_LIVE_BUNDLE")?);
    let slow_bundle = PathBuf::from(env("ZEN_AGENT_GIT_LIVE_SLOW_BUNDLE")?);
    let mut evidence = BTreeMap::<String, Value>::new();
    let started = time::OffsetDateTime::now_utc().unix_timestamp().to_string();
    let slow = RunningService::start(&root.join("slow"), &control, Some(&slow_bundle)).await?;
    let result = slow_sequence(&slow, &control, &mut evidence).await;
    if let Err(error) = &result {
        eprintln!("READONLY_GIT_PRODUCT_LIVE slow_sequence_failed={error:#}");
    }
    let slow_runtime = slow.close().await?;
    result?;
    let main = RunningService::start(&root.join("product"), &control, Some(&bundle)).await?;
    let result = product_sequence(&main, &mut evidence).await;
    let main_runtime = main.close().await?;
    result?;
    let peer = RunningService::start(&root.join("peer"), &control, Some(&bundle)).await?;
    let result = workspace_sequence(&peer, &mut evidence).await;
    let peer_runtime = peer.close().await?;
    result?;
    let missing = RunningService::start(&root.join("missing"), &control, None).await?;
    let result = async {
        let session =
            start_session_in_directory(missing.endpoint.clone(), missing.source.clone()).await?;
        assert_git_visibility(&missing.endpoint, &session.session_id, false).await?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let missing_runtime = missing.close().await?;
    result?;
    evidence.insert(
        "missing_runtime_hidden".into(),
        json!({"model_visible":false}),
    );
    let ended = (time::OffsetDateTime::now_utc().unix_timestamp() + 1).to_string();
    let events = control.command(&[
        "events",
        "--since",
        &started,
        "--until",
        &ended,
        "--filter",
        "label=io.zen-agent.schema=v0.20.0-m2",
        "--filter",
        "event=start",
        "--format",
        "{{json .}}",
    ])?;
    let mut starts = BTreeMap::<String, u64>::new();
    for line in events.lines().filter(|s| !s.is_empty()) {
        let value: Value = serde_json::from_str(line)?;
        if let Some(id) = value["Actor"]["Attributes"]["io.zen-agent.execution"].as_str() {
            *starts.entry(id.into()).or_default() += 1;
        }
    }
    let mut actual_activations = 0;
    for value in evidence.values_mut() {
        if let Some(id) = value
            .get("execution_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
        {
            let expected = value["expected_activations"]
                .as_u64()
                .context("live.activation_expectation")?;
            let actual = starts.get(&id).copied().unwrap_or(0);
            ensure!(
                actual == expected,
                "live.activation_count:{id}:{actual}/{expected}"
            );
            value["docker_start_events"] = json!(actual);
            actual_activations += actual;
            let filter = format!("label=io.zen-agent.execution={id}");
            ensure!(
                control
                    .command(&["ps", "-a", "--filter", &filter, "--format", "{{.ID}}"])?
                    .trim()
                    .is_empty(),
                "live.owned_container_residue"
            );
        }
    }
    ensure!(actual_activations >= 10, "live.no_positive_runtime_control");
    let transient = [main_runtime, peer_runtime, slow_runtime, missing_runtime]
        .iter()
        .map(|root| transient_views(root))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        transient.iter().all(|count| *count == 0),
        "live.snapshot_residue"
    );
    evidence.insert("cleanup".into(), json!({"owned_containers":0,"starting_or_running_intents":0,"temporary_query_views":transient,"docker_start_events":actual_activations,"lease_evidence":"each activated execution has one terminal audit and no owned Docker execution root or container; in-memory registry is not inspected","worker_process_evidence":"contained workers cannot survive removal of their containers; host control processes checked by runner"}));
    for required in CASES {
        ensure!(
            evidence.contains_key(*required),
            "live.missing_case:{required}"
        );
    }
    let report = json!({"schema_revision":"v0.22.0-readonly-git-development-v1","status":"DEV_PASS","release_ready":false,"route":"grpc_scoped_approval_coordinator_docker_static_git","required_cases":CASES,"cases":evidence});
    let report_path = PathBuf::from(env("ZEN_AGENT_GIT_LIVE_OBSERVATION")?);
    std::fs::write(&report_path, serde_json::to_vec_pretty(&report)?)?;
    eprintln!(
        "READONLY_GIT_PRODUCT_LIVE cases={} activations={} cleanup=0 status=DEV_PASS",
        CASES.len(),
        actual_activations
    );
    Ok(())
}

async fn product_sequence(
    service: &RunningService,
    evidence: &mut BTreeMap<String, Value>,
) -> Result<()> {
    let repo = service.source.join("one");
    fixture(&repo)?;
    let other = service.source.join("two");
    fixture(&other)?;
    let before = source_hash(&service.source)?;
    let session = start_session_in_directory(service.endpoint.clone(), repo.clone()).await?;
    assert_git_visibility(&service.endpoint, &session.session_id, true).await?;
    for (case, tool, input, expected) in [
        (
            "status",
            "native.git.status",
            json!({}),
            vec![" M notes.txt", "A  staged.txt", "?? untracked.txt"],
        ),
        (
            "log",
            "native.git.log",
            json!({"max_count":1}),
            vec!["baseline"],
        ),
        (
            "diff_working",
            "native.git.diff",
            json!({"scope":"working_tree"}),
            vec!["hello changed"],
        ),
        (
            "diff_staged",
            "native.git.diff",
            json!({"scope":"staged"}),
            vec!["staged content"],
        ),
        (
            "show_path",
            "native.git.show",
            json!({"ref":"HEAD","path":"notes.txt"}),
            vec!["hello\n"],
        ),
        (
            "show_commit_filtered",
            "native.git.show",
            json!({"ref_name":"HEAD"}),
            vec!["baseline"],
        ),
        (
            "output_budget",
            "native.git.show",
            json!({"ref_name":"HEAD","path":"large.txt","max_output_bytes":2048}),
            vec![],
        ),
    ] {
        eprintln!("READONLY_GIT_PRODUCT_LIVE case={case}");
        let pending = request(service, &session.session_id, tool, &input).await?;
        let request_id = pending.approval_request_id.clone();
        decide(
            service,
            &request_id,
            "approve",
            if case == "status" {
                ApprovalScopeSnapshot::Session
            } else {
                ApprovalScopeSnapshot::Once
            },
        )
        .await?;
        let done = terminal(&service.endpoint, &session.session_id, "COMPLETED").await?;
        let output = tool_output(&service.pool, &done.latest_task_id, tool).await?;
        let parsed: zen_agent_domain::ReadonlyGitQueryOutput =
            serde_json::from_str(&output).context("live.worker_reply_decode")?;
        ensure!(
            !output.contains("V0220_SYNTHETIC_HISTORY_SECRET")
                && !output.contains(".env")
                && !output.contains(&repo.to_string_lossy().to_string()),
            "live.output_disclosure"
        );
        for expected in expected {
            ensure!(
                parsed.output_text.contains(expected),
                "live.query_mismatch:{case}:{expected}"
            );
        }
        if case == "output_budget" {
            ensure!(
                output.len() <= 2048 && parsed.summary.truncated,
                "live.output_budget"
            );
        }
        if case == "show_commit_filtered" {
            ensure!(parsed.filtered_path_count > 0, "live.history_filter_count");
        }
        let mut audit = execution_evidence(&service.pool, &request_id, true).await?;
        audit["input_digest"] = json!(hash_bytes(serde_json::to_string(&input)?.as_bytes()));
        audit["output_digest"] = json!(hash_bytes(output.as_bytes()));
        audit["output_bytes"] = json!(output.len());
        evidence.insert(case.into(), audit);
    }
    ensure!(
        before == source_hash(&service.source)?,
        "live.host_written_by_query"
    );
    evidence.insert("host_unchanged".into(), json!({"before":before,"after":source_hash(&service.source)?,"covers":"HEAD,index,refs,objects,workfiles of both synthetic repositories"}));
    for (case, tool, input) in [
        (
            "sensitive_path",
            "native.git.show",
            format!("{}", json!({"ref_name":"HEAD","path":".env"})),
        ),
        (
            "input_budget",
            "native.git.status",
            format!("{{{}}}", " ".repeat(65537)),
        ),
    ] {
        let before = activations(&service.pool).await?;
        eprintln!("READONLY_GIT_PRODUCT_LIVE case={case}");
        let result = submit_prompt(
            service.endpoint.clone(),
            session.session_id.clone(),
            format!("tool:{tool} {input}"),
        )
        .await;
        ensure!(
            result.is_err()
                || result
                    .as_ref()
                    .is_ok_and(|r| r.task_lifecycle_state == "FAILED"),
            "live.invalid_input_admitted:{case}"
        );
        ensure!(
            activations(&service.pool).await? == before,
            "live.invalid_input_started"
        );
        evidence.insert(case.into(), json!({"rejected":true,"activations":0}));
    }
    eprintln!("READONLY_GIT_PRODUCT_LIVE case=denied_no_activation");
    let pending = request(
        service,
        &session.session_id,
        "native.git.status",
        &json!({}),
    )
    .await?;
    decide(
        service,
        &pending.approval_request_id,
        "deny",
        ApprovalScopeSnapshot::Once,
    )
    .await?;
    terminal(&service.endpoint, &session.session_id, "CANCELED").await?;
    evidence.insert(
        "denied_no_activation".into(),
        execution_evidence(&service.pool, &pending.approval_request_id, false).await?,
    );
    for case in ["source_changed", "snapshot_changed"] {
        eprintln!("READONLY_GIT_PRODUCT_LIVE case={case}");
        let pending = request(
            service,
            &session.session_id,
            "native.git.status",
            &json!({}),
        )
        .await?;
        let original = std::fs::read(repo.join("notes.txt"))?;
        if case == "source_changed" {
            std::fs::write(repo.join("notes.txt"), "resource changed by test host\n")?;
        } else {
            let view =
                find_query_view(&service.runtime_root)?.context("live.prepared_view_missing")?;
            std::fs::write(
                view.join("notes.txt"),
                "private view changed by test host\n",
            )?;
        }
        let _ = decide(
            service,
            &pending.approval_request_id,
            "approve",
            ApprovalScopeSnapshot::Once,
        )
        .await;
        let result = terminal(&service.endpoint, &session.session_id, "FAILED").await;
        std::fs::write(repo.join("notes.txt"), original)?;
        result?;
        evidence.insert(
            case.into(),
            execution_evidence(&service.pool, &pending.approval_request_id, false).await?,
        );
        ensure!(
            transient_views(&service.runtime_root)? == 0,
            "live.changed_view_residue"
        );
    }
    eprintln!("READONLY_GIT_PRODUCT_LIVE case=snapshot_budget");
    let oversized = repo.join("oversized.bin");
    std::fs::File::create(&oversized)?.set_len(268435457)?;
    let count = activations(&service.pool).await?;
    let result = submit_prompt(
        service.endpoint.clone(),
        session.session_id.clone(),
        "tool:native.git.status {}".into(),
    )
    .await;
    std::fs::remove_file(oversized)?;
    ensure!(
        result.is_err()
            || result
                .as_ref()
                .is_ok_and(|r| r.task_lifecycle_state == "FAILED"),
        "live.snapshot_budget_admitted"
    );
    ensure!(
        activations(&service.pool).await? == count && transient_views(&service.runtime_root)? == 0,
        "live.snapshot_budget_started_or_leaked"
    );
    evidence.insert(
        "snapshot_budget".into(),
        json!({"rejected":true,"activations":0,"temporary_query_views":0}),
    );
    eprintln!("READONLY_GIT_PRODUCT_LIVE case=workspace_isolation_repository");
    let cross = start_session_in_directory(service.endpoint.clone(), other).await?;
    let pending = request(service, &cross.session_id, "native.git.status", &json!({})).await?;
    let first: String = sqlx::query_scalar(
        "SELECT candidate_grant_scope_digest FROM scoped_approval_requests_v1 WHERE request_id=?",
    )
    .bind(evidence["status"]["request_id"].as_str())
    .fetch_one(&service.pool)
    .await?;
    let second: String = sqlx::query_scalar(
        "SELECT candidate_grant_scope_digest FROM scoped_approval_requests_v1 WHERE request_id=?",
    )
    .bind(&pending.approval_request_id)
    .fetch_one(&service.pool)
    .await?;
    ensure!(first != second, "live.cross_repository_grant_reused");
    decide(
        service,
        &pending.approval_request_id,
        "deny",
        ApprovalScopeSnapshot::Once,
    )
    .await?;
    evidence.insert("workspace_isolation".into(), json!({"fresh_approval":true,"grant_digest_differs":true,"different_repository_and_session":true,"original_grant_digest":first,"original_session_id":session.session_id}));
    // Isolated authority fault injection. It is confined to this test database
    // and cannot become a model parameter or weaken a production authority.
    eprintln!("READONLY_GIT_PRODUCT_LIVE case=preaudit_no_activation");
    sqlx::query("CREATE TRIGGER git_live_prepared_audit_fault BEFORE INSERT ON execution_audit_events_v1 WHEN NEW.event_kind='PREPARED_RECORDED' BEGIN SELECT RAISE(ABORT,'git_live_audit_fault'); END").execute(&service.pool).await?;
    let pending = request(
        service,
        &session.session_id,
        "native.git.status",
        &json!({}),
    )
    .await?;
    let _ = decide(
        service,
        &pending.approval_request_id,
        "approve",
        ApprovalScopeSnapshot::Once,
    )
    .await;
    terminal(&service.endpoint, &session.session_id, "FAILED").await?;
    sqlx::query("DROP TRIGGER git_live_prepared_audit_fault")
        .execute(&service.pool)
        .await?;
    evidence.insert(
        "preaudit_no_activation".into(),
        execution_evidence(&service.pool, &pending.approval_request_id, false).await?,
    );
    assert_git_visibility(&service.endpoint, &session.session_id, false).await?;
    let state: String =
        sqlx::query_scalar("SELECT breaker_state FROM effect_audit_breaker_v1 WHERE singleton=1")
            .fetch_one(&service.pool)
            .await?;
    ensure!(state == "OPEN", "live.audit_breaker_not_open");
    let before_activation = activations(&service.pool).await?;
    if let Ok(pending) = submit_prompt(
        service.endpoint.clone(),
        session.session_id.clone(),
        "tool:native.git.status {}".into(),
    )
    .await
    {
        if !pending.approval_request_id.is_empty() {
            let _ = decide(
                service,
                &pending.approval_request_id,
                "approve",
                ApprovalScopeSnapshot::Once,
            )
            .await;
        }
    }
    ensure!(
        activations(&service.pool).await? == before_activation,
        "live.open_breaker_started"
    );
    evidence.insert(
        "breaker_closed_admission".into(),
        json!({"breaker":"OPEN","model_visible":false,"activations":0}),
    );
    ensure!(
        source_hash(&service.source)? == before,
        "live.host_content_changed"
    );
    Ok(())
}

async fn workspace_sequence(
    service: &RunningService,
    evidence: &mut BTreeMap<String, Value>,
) -> Result<()> {
    eprintln!("READONLY_GIT_PRODUCT_LIVE case=workspace_isolation_authorization");
    let original = evidence["workspace_isolation"].clone();
    let foreign_session = original["original_session_id"]
        .as_str()
        .context("live.original_session")?;
    ensure!(
        submit_prompt(
            service.endpoint.clone(),
            foreign_session.into(),
            "tool:native.git.status {}".into()
        )
        .await
        .is_err(),
        "live.foreign_workspace_session_admitted"
    );
    let repo = service.source.join("one");
    fixture(&repo)?;
    let before = source_hash(&service.source)?;
    let session = start_session_in_directory(service.endpoint.clone(), repo).await?;
    assert_git_visibility(&service.endpoint, &session.session_id, true).await?;
    let pending = request(
        service,
        &session.session_id,
        "native.git.status",
        &json!({}),
    )
    .await?;
    let digest: String = sqlx::query_scalar(
        "SELECT candidate_grant_scope_digest FROM scoped_approval_requests_v1 WHERE request_id=?",
    )
    .bind(&pending.approval_request_id)
    .fetch_one(&service.pool)
    .await?;
    ensure!(
        Some(digest.as_str()) != original["original_grant_digest"].as_str(),
        "live.cross_workspace_grant_reused"
    );
    decide(
        service,
        &pending.approval_request_id,
        "approve",
        ApprovalScopeSnapshot::Once,
    )
    .await?;
    let done = terminal(&service.endpoint, &session.session_id, "COMPLETED").await?;
    let output = tool_output(&service.pool, &done.latest_task_id, "native.git.status").await?;
    let parsed: zen_agent_domain::ReadonlyGitQueryOutput = serde_json::from_str(&output)?;
    ensure!(
        parsed.output_text.contains(" M notes.txt") && source_hash(&service.source)? == before,
        "live.peer_control_failed"
    );
    let mut audit = execution_evidence(&service.pool, &pending.approval_request_id, true).await?;
    audit["fresh_approval"] = json!(true);
    audit["grant_digest_differs"] = json!(true);
    audit["separate_authorization_roots"] = json!(true);
    audit["foreign_session_rejected"] = json!(true);
    audit["different_repository_and_session"] = json!(true);
    audit["input_digest"] = json!(hash_bytes(b"{}"));
    audit["output_digest"] = json!(hash_bytes(output.as_bytes()));
    audit["host_before"] = json!(before);
    audit["host_after"] = json!(source_hash(&service.source)?);
    evidence.insert("workspace_isolation".into(), audit);
    Ok(())
}

async fn slow_sequence(
    service: &RunningService,
    control: &LiveControl,
    evidence: &mut BTreeMap<String, Value>,
) -> Result<()> {
    let repo = service.source.join("one");
    fixture(&repo)?;
    let before = source_hash(&service.source)?;
    let session = start_session_in_directory(service.endpoint.clone(), repo).await?;
    assert_git_visibility(&service.endpoint, &session.session_id, true).await?;
    for case in ["cancel", "timeout"] {
        eprintln!("READONLY_GIT_PRODUCT_LIVE case={case}");
        let pending = request(
            service,
            &session.session_id,
            "native.git.status",
            &json!({}),
        )
        .await?;
        let request_id = pending.approval_request_id.clone();
        let endpoint = service.endpoint.clone();
        let id = request_id.clone();
        let started = std::time::Instant::now();
        let approval = tokio::spawn(async move {
            respond_approval_scoped(
                endpoint,
                response(&id, "approve", ApprovalScopeSnapshot::Once),
            )
            .await
        });
        // One-shot audit remains STARTING until the terminal protocol reply.
        // Observe the actual worker in its exact owned container before either
        // canceling it or waiting for the fixed wall-clock deadline.
        let execution: String = sqlx::query_scalar(
            "SELECT requested_execution_id FROM scoped_approval_requests_v1 WHERE request_id=?",
        )
        .bind(&request_id)
        .fetch_one(&service.pool)
        .await?;
        let filter = format!("label=io.zen-agent.execution={execution}");
        let mut running = false;
        let mut observation_logged = false;
        for _ in 0..100 {
            let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM execution_intents_v1 WHERE request_id=? AND lifecycle_state='STARTING'").bind(&request_id).fetch_one(&service.pool).await?;
            if count == 1 {
                let containers = control.command(&[
                    "ps",
                    "--no-trunc",
                    "--filter",
                    &filter,
                    "--format",
                    "{{.ID}}",
                ])?;
                let ids: Vec<_> = containers.lines().filter(|id| !id.is_empty()).collect();
                ensure!(ids.len() <= 1, "live.duplicate_running_container");
                if let Some(id) = ids.first() {
                    ensure!(
                        id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
                        "live.container_identity"
                    );
                    let processes = control.command(&["top", id, "-eo", "pid,args"])?;
                    if !observation_logged {
                        eprintln!(
                            "READONLY_GIT_PRODUCT_LIVE worker_observation={}",
                            processes.chars().take(512).collect::<String>()
                        );
                        observation_logged = true;
                    }
                    if processes.lines().any(|line| {
                        let mut args = line.split_whitespace();
                        args.next().is_some_and(|pid| {
                            !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())
                        }) && args.next().is_some_and(|program| {
                            program.rsplit('/').next() == Some("zen-agent-git-query")
                        }) && args.next() == Some("--protocol")
                            && args.next() == Some("v0.22.0-readonly-git-query-v1")
                    }) {
                        running = true;
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        ensure!(running, "live.no_running_worker_control:{case}");
        if case == "cancel" {
            let turn: String = sqlx::query_scalar(
                "SELECT turn_id FROM scoped_approval_requests_v1 WHERE request_id=?",
            )
            .bind(&request_id)
            .fetch_one(&service.pool)
            .await?;
            SessionControlClient::connect(service.endpoint.clone())
                .await?
                .cancel_turn(CancelTurnRequest {
                    session_id: session.session_id.clone(),
                    turn_id: turn,
                    reason: "git.live.cancel".into(),
                    request_id: uuid::Uuid::new_v4().to_string(),
                })
                .await?;
        }
        let _ = tokio::time::timeout(Duration::from_secs(45), approval)
            .await
            .context("live.approval_timeout")??;
        terminal(
            &service.endpoint,
            &session.session_id,
            if case == "cancel" {
                "CANCELED"
            } else {
                "FAILED"
            },
        )
        .await?;
        let mut audit = execution_evidence(&service.pool, &request_id, true).await?;
        let reason = audit["reason"].as_str().unwrap_or_default();
        // The existing coordinator records an ambiguous start when cancellation
        // or timeout interrupts the terminal reply, even after absence is proven.
        ensure!(
            reason == "execution.start_ambiguous",
            "live.slow_reason:{case}:{reason}"
        );
        let elapsed = started.elapsed().as_millis();
        ensure!(
            elapsed < 45000 && (case == "cancel" || elapsed >= 10000),
            "live.slow_deadline"
        );
        audit["test_only_descriptor"] = json!(true);
        audit["observed_worker_running"] = json!(running);
        audit["trigger"] = json!(case);
        audit["planned_wall_clock_ms"] = json!(10000);
        audit["worker_sleep_ms"] = json!(60000);
        audit["elapsed_ms"] = json!(elapsed);
        evidence.insert(case.into(), audit);
        ensure!(
            transient_views(&service.runtime_root)? == 0,
            "live.slow_snapshot_residue"
        );
    }
    ensure!(
        source_hash(&service.source)? == before,
        "live.slow_host_changed"
    );
    Ok(())
}

async fn request(
    service: &RunningService,
    session: &str,
    tool: &str,
    input: &Value,
) -> Result<zen_agent_client::SubmitPromptSnapshot> {
    let pending = submit_prompt(
        service.endpoint.clone(),
        session.into(),
        format!("tool:{tool} {input}"),
    )
    .await?;
    ensure!(
        pending.task_lifecycle_state == "WAITING_APPROVAL"
            && !pending.approval_request_id.is_empty(),
        "live.scoped_approval_missing:{tool}:{pending:?}"
    );
    Ok(pending)
}
fn response(
    id: &str,
    decision: &str,
    scope: ApprovalScopeSnapshot,
) -> ScopedApprovalResponseRequest {
    ScopedApprovalResponseRequest {
        approval_request_id: id.into(),
        session_id: String::new(),
        turn_id: String::new(),
        tool_call_id: String::new(),
        request_id: String::new(),
        decision: decision.into(),
        note: "readonly Git live gate".into(),
        approval_scope: scope,
    }
}
async fn decide(
    service: &RunningService,
    id: &str,
    decision: &str,
    scope: ApprovalScopeSnapshot,
) -> Result<()> {
    respond_approval_scoped(service.endpoint.clone(), response(id, decision, scope)).await?;
    Ok(())
}
async fn activations(pool: &sqlx::SqlitePool) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM execution_intents_v1 WHERE activation_attempted_at IS NOT NULL",
    )
    .fetch_one(pool)
    .await?)
}
async fn tool_output(pool: &sqlx::SqlitePool, task: &str, tool: &str) -> Result<String> {
    Ok(sqlx::query_scalar("SELECT output_json FROM tool_calls WHERE task_id=? AND tool_name=? AND lifecycle_state='SUCCEEDED'").bind(task).bind(tool).fetch_one(pool).await?)
}
async fn execution_evidence(
    pool: &sqlx::SqlitePool,
    request: &str,
    activated: bool,
) -> Result<Value> {
    let (id, descriptor, plan): (String, String, String) = sqlx::query_as("SELECT requested_execution_id,tool_descriptor_digest,execution_plan_digest FROM scoped_approval_requests_v1 WHERE request_id=?").bind(request).fetch_one(pool).await?;
    let audit: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT lifecycle_state,final_reason_code FROM execution_intents_v1 WHERE execution_id=?",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await?;
    let starting: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM execution_audit_events_v1 WHERE execution_id=? AND event_kind='STARTING_RECORDED'").bind(&id).fetch_one(pool).await?;
    ensure!(starting == i64::from(activated), "live.start_audit_count");
    if activated {
        ensure!(
            audit.as_ref().is_some_and(|(state, _)| matches!(
                state.as_str(),
                "SUCCEEDED" | "FAILED" | "ABORTED" | "START_AMBIGUOUS"
            )),
            "live.terminal_audit_missing"
        );
        let terminal: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM execution_audit_events_v1 WHERE execution_id=? AND event_kind IN ('SUCCEEDED','FAILED','ABORTED','START_AMBIGUOUS')").bind(&id).fetch_one(pool).await?;
        ensure!(terminal == 1, "live.terminal_audit_count");
    }
    Ok(
        json!({"request_id":request,"execution_id":id,"descriptor_digest":descriptor,"execution_plan_digest":plan,"expected_activations":u64::from(activated),"starting_audit_count":starting,"state":audit.as_ref().map(|v|v.0.as_str()),"reason":audit.as_ref().and_then(|v|v.1.as_deref())}),
    )
}
async fn assert_git_visibility(endpoint: &str, session: &str, visible: bool) -> Result<()> {
    let diagnostics = DiagnosticsControlClient::connect(endpoint.to_owned())
        .await?
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: session.into(),
            ..Default::default()
        })
        .await?
        .into_inner();
    let tools = diagnostics
        .tool_diagnostics
        .context("live.tools_missing")?
        .tools;
    let git: Vec<_> = tools
        .iter()
        .filter(|tool| tool.name.starts_with("native.git."))
        .collect();
    ensure!(
        git.len() == 4 && git.iter().all(|tool| tool.model_visible == visible),
        "live.git_readiness:{visible}:{git:?}"
    );
    Ok(())
}
fn fixture(root: &Path) -> Result<()> {
    std::fs::create_dir(root)?;
    std::fs::write(root.join("empty-config"), b"")?;
    git(root, &["init", "--initial-branch=main"])?;
    git(root, &["config", "core.autocrlf", "false"])?;
    std::fs::write(root.join("notes.txt"), "hello\n")?;
    std::fs::write(root.join("large.txt"), "q".repeat(120000))?;
    std::fs::write(root.join(".env"), "V0220_SYNTHETIC_HISTORY_SECRET\n")?;
    git(root, &["add", "--", "notes.txt", "large.txt", ".env"])?;
    git(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            "baseline",
        ],
    )?;
    std::fs::write(root.join("notes.txt"), "hello changed\n")?;
    std::fs::write(root.join("staged.txt"), "staged content\n")?;
    git(root, &["add", "--", "staged.txt"])?;
    std::fs::write(root.join("untracked.txt"), "untracked content\n")?;
    Ok(())
}
fn git(root: &Path, args: &[&str]) -> Result<()> {
    let executable = PathBuf::from(env("ZEN_AGENT_TEST_GIT")?);
    ensure!(
        executable.is_absolute()
            && hex_file(&executable)? == env("ZEN_AGENT_GIT_LIVE_FIXTURE_SHA256")?,
        "BLOCKED:fixture_git_identity"
    );
    let mut command = Command::new(executable);
    command
        .args(["-c", "core.hooksPath=", "-c", "maintenance.auto=false"])
        .args(args)
        .current_dir(root)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("empty-config"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z");
    if let Some(system) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system);
    }
    let result = command.output()?;
    ensure!(
        result.status.success() && result.stdout.len() <= 4096 && result.stderr.len() <= 4096,
        "live.fixture_git_failed"
    );
    Ok(())
}
fn source_hash(root: &Path) -> Result<String> {
    fn walk(root: &Path, path: &Path, records: &mut BTreeMap<String, String>) -> Result<()> {
        for entry in std::fs::read_dir(path)? {
            let path = entry?.path();
            let meta = std::fs::symlink_metadata(&path)?;
            ensure!(!meta.file_type().is_symlink(), "live.fixture_link");
            if meta.is_dir() {
                walk(root, &path, records)?;
            } else {
                records.insert(
                    path.strip_prefix(root)?
                        .to_string_lossy()
                        .replace('\\', "/"),
                    hex_file(&path)?,
                );
            }
        }
        Ok(())
    }
    let mut records = BTreeMap::new();
    walk(root, root, &mut records)?;
    Ok(hash_bytes(&serde_json::to_vec(&records)?))
}
fn find_query_view(root: &Path) -> Result<Option<PathBuf>> {
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_dir() && path.join("source-binding.json").is_file() {
            for child in std::fs::read_dir(path)? {
                let child = child?.path();
                if child.is_dir() && child.join(".git").is_dir() {
                    return Ok(Some(child));
                }
            }
        }
    }
    Ok(None)
}
fn transient_views(root: &Path) -> Result<u64> {
    let mut count = 0;
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_dir() && path.join("source-binding.json").is_file() {
            count += 1;
        }
    }
    let docker = root.join("sandbox/docker");
    if docker.exists() {
        for entry in std::fs::read_dir(docker)? {
            let path = entry?.path();
            ensure!(
                path.is_dir() && path.join(".zen-agent-execution-owner-v1.json").is_file(),
                "live.unrecognized_execution_root"
            );
            count += 1;
        }
    }
    Ok(count)
}
