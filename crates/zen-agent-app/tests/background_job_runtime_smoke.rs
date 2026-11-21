use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{
    MemoryArchivistMode, MemoryArchivistPreset, MemoryArchivistThresholds, MemoryArchivistTrigger,
    MemoryDepositionPolicy,
};

fn threshold_policy() -> MemoryDepositionPolicy {
    MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::Threshold,
        preset: MemoryArchivistPreset::Threshold,
        thresholds: MemoryArchivistThresholds {
            enabled: true,
            ..MemoryArchivistThresholds::default()
        },
        ..MemoryDepositionPolicy::default()
    }
}

fn threshold_policy_with_counts(
    turn_count: u32,
    tool_call_count: u32,
    context_pressure_basis_points: u16,
) -> MemoryDepositionPolicy {
    let mut policy = threshold_policy();
    policy.thresholds.turn_count = turn_count;
    policy.thresholds.tool_call_count = tool_call_count;
    policy.thresholds.context_pressure_basis_points = context_pressure_basis_points;
    policy.thresholds.min_token_growth = 0;
    policy.thresholds.min_tool_calls = 0;
    policy.thresholds.min_turns_between = 0;
    policy
}

#[tokio::test]
async fn scheduler_enqueues_archivist_when_turn_threshold_is_met() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(threshold_policy_with_counts(1, 0, 0))
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "completed threshold turn".to_owned(),
        )
        .await?;

    let ran = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    assert_eq!(ran.executed_job_count, 1);
    assert_eq!(ran.failed_job_count, 0);

    let tasks = service
        .task()
        .list_session_tasks(started.session_id.clone())
        .await?;
    let check_task = tasks
        .iter()
        .find(|task| task.input_text == "memory archivist threshold evaluation")
        .expect("threshold check task");
    let check_jobs = service
        .task()
        .list_task_background_jobs(check_task.task_id.clone())
        .await?;
    let check = check_jobs
        .iter()
        .find(|job| job.job_type == "memory_deposition.threshold_check")
        .expect("threshold check job");
    assert_eq!(check.lifecycle_state, "SUCCEEDED");
    let output = check.output_json.as_deref().expect("threshold output");
    assert!(output.contains("\"outcome\":\"turn_count\""));
    assert!(output.contains("\"fired\":true"));
    assert!(output.contains("\"turn_count\":1"));
    assert!(!output.contains("completed threshold turn"));

    let archivist_task = tasks
        .iter()
        .find(|task| task.input_text == "memory archivist threshold extraction")
        .expect("threshold archivist task");
    let archivist_jobs = service
        .task()
        .list_task_background_jobs(archivist_task.task_id.clone())
        .await?;
    assert_eq!(archivist_jobs.len(), 1);
    assert_eq!(archivist_jobs[0].job_type, "memory_deposition.archivist");
    assert_eq!(archivist_jobs[0].lifecycle_state, "PENDING");
    Ok(())
}

#[tokio::test]
async fn context_pressure_threshold_reuses_prompt_assembly_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(threshold_policy_with_counts(0, 0, 1))
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "measure existing pressure".to_owned(),
        )
        .await?;
    service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;

    let tasks = service
        .task()
        .list_session_tasks(started.session_id)
        .await?;
    let check_task = tasks
        .iter()
        .find(|task| task.input_text == "memory archivist threshold evaluation")
        .expect("threshold check task");
    let jobs = service
        .task()
        .list_task_background_jobs(check_task.task_id.clone())
        .await?;
    let output = jobs[0].output_json.as_deref().expect("threshold output");
    assert!(output.contains("\"outcome\":\"context_pressure\""));
    assert!(output.contains("\"context_pressure_basis_points\":"));
    assert!(!output.contains("measure existing pressure"));
    Ok(())
}

#[tokio::test]
async fn archivist_gate_requires_tool_call_floor_and_in_progress_lock() -> Result<()> {
    let mut policy = threshold_policy_with_counts(1, 1, 0);
    policy.thresholds.min_token_growth = 0;
    policy.thresholds.min_tool_calls = 8;
    policy.thresholds.min_turns_between = 1;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "first turn below m4 gate".to_owned(),
        )
        .await?;

    service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let tasks = service
        .task()
        .list_session_tasks(started.session_id.clone())
        .await?;
    let check_task = tasks
        .iter()
        .find(|task| task.input_text == "memory archivist threshold evaluation")
        .expect("threshold check task");
    let jobs = service
        .task()
        .list_task_background_jobs(check_task.task_id.clone())
        .await?;
    let output = jobs[0].output_json.as_deref().expect("threshold output");
    assert!(
        output.contains("\"outcome\":\"minimum_tool_calls_not_met\""),
        "{output}"
    );
    assert!(output.contains("\"fired\":false"), "{output}");
    assert!(output.contains("\"tool_call_count\":0"), "{output}");
    assert!(!output.contains("first turn below m4 gate"));

    service
        .task()
        .enqueue_memory_archivist_for_test(started.session_id.clone(), started.workspace_id.clone())
        .await?;
    service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;

    let tasks = service
        .task()
        .list_session_tasks(started.session_id)
        .await?;
    let archivist_extractions = tasks
        .iter()
        .filter(|task| task.input_text == "memory archivist threshold extraction")
        .count();
    assert!(archivist_extractions <= 1);
    Ok(())
}

#[tokio::test]
async fn failed_threshold_archivist_does_not_block_prompt_or_scheduler() -> Result<()> {
    let mut policy = threshold_policy_with_counts(1, 0, 0);
    policy.timeout_ms = 1;
    policy.thresholds.timeout_ms = 1;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_deposition_slow(25)
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "first bounded turn".to_owned())
        .await?;

    let check_tick = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    assert_eq!(check_tick.failed_job_count, 0);
    let extraction_tick = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    assert_eq!(extraction_tick.executed_job_count, 1);
    assert_eq!(extraction_tick.failed_job_count, 0);

    let runs = service
        .memory()
        .list_latest_memory_deposition_runs_for_test(&started.workspace_id, 10)
        .await?;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].degraded_count, 1);
    assert_eq!(
        runs[0]
            .degraded_reason
            .expect("controlled degraded reason")
            .as_str(),
        "timeout"
    );

    let later = service
        .session()
        .submit_prompt(started.session_id, "later prompt still succeeds".to_owned())
        .await?;
    assert_eq!(later.task_lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn archivist_source_budget_keeps_unscanned_events_pending() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        max_source_events: 1,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "remember that I prefer bounded source ranges".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "remember that I prefer a second bounded source".to_owned(),
        )
        .await?;
    service
        .task()
        .enqueue_memory_archivist_for_test(started.session_id.clone(), started.workspace_id.clone())
        .await?;
    service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;

    let runs = service
        .memory()
        .list_latest_memory_deposition_runs_for_test(&started.workspace_id, 10)
        .await?;
    assert_eq!(runs[0].degraded_count, 0);
    assert_eq!(runs[0].source_sequence_end, Some(1));
    let continued = service
        .memory()
        .run_memory_archivist_for_test(started.workspace_id, Some(started.session_id))
        .await?;
    assert_eq!(continued.source_sequence_start, Some(2));
    assert_eq!(continued.source_sequence_end, Some(2));
    Ok(())
}

#[tokio::test]
async fn threshold_preset_registers_metadata_only_check_job() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(threshold_policy())
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "secret=must-not-enter-threshold-job".to_owned(),
        )
        .await?;

    let tasks = service
        .task()
        .list_session_tasks(started.session_id.clone())
        .await?;
    let check_task = tasks
        .iter()
        .find(|task| task.input_text == "memory archivist threshold evaluation")
        .expect("threshold check task");
    let jobs = service
        .task()
        .list_task_background_jobs(check_task.task_id.clone())
        .await?;
    let check = jobs
        .iter()
        .find(|job| job.job_type == "memory_deposition.threshold_check")
        .expect("threshold check should be pending");
    assert_eq!(check.lifecycle_state, "PENDING");
    assert!(check.payload_json.contains("v0.8.5-m3-threshold-check-v1"));
    assert!(check.payload_json.contains(&started.workspace_id));
    assert!(check.payload_json.contains(&started.session_id));
    assert!(!check.payload_json.contains("must-not-enter-threshold-job"));

    let candidates = service
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&started.workspace_id, 10)
        .await?;
    assert!(candidates.is_empty());
    Ok(())
}

#[tokio::test]
async fn explicit_only_does_not_register_threshold_check_job() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        preset: MemoryArchivistPreset::ExplicitOnly,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(started.session_id, "ordinary completed turn".to_owned())
        .await?;
    let jobs = service
        .task()
        .list_task_background_jobs(submitted.task_id)
        .await?;
    assert!(jobs
        .iter()
        .all(|job| job.job_type != "memory_deposition.threshold_check"));
    Ok(())
}

#[tokio::test]
async fn pending_threshold_check_suppresses_duplicate_session_registration() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(threshold_policy())
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "first turn".to_owned())
        .await?;
    service
        .session()
        .submit_prompt(started.session_id, "second turn".to_owned())
        .await?;
    let tasks = service.task().list_tasks().await?;
    let checks = tasks
        .iter()
        .filter(|task| task.input_text == "memory archivist threshold evaluation")
        .count();
    assert_eq!(checks, 1);
    Ok(())
}

#[tokio::test]
async fn memory_archivist_background_job_is_queued_not_inline() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let job = service
        .task()
        .enqueue_memory_archivist_for_test(started.session_id.clone(), started.workspace_id.clone())
        .await?;
    assert_eq!(job.job_type, "memory_deposition.archivist");
    assert_eq!(job.lifecycle_state, "PENDING");

    let candidates = service
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&started.workspace_id, 10)
        .await?;
    assert!(candidates.is_empty());
    Ok(())
}

#[tokio::test]
async fn scheduler_tick_runs_memory_archivist_background_job() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "Decision: use concise implementation plans".to_owned(),
        )
        .await?;
    service
        .task()
        .enqueue_memory_archivist_for_test(started.session_id.clone(), started.workspace_id.clone())
        .await?;

    let ran = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    assert_eq!(ran.executed_job_count, 1);
    assert_eq!(ran.failed_job_count, 0);

    let candidates = service
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&started.workspace_id, 10)
        .await?;
    assert!(!candidates.is_empty());
    Ok(())
}

#[tokio::test]
async fn background_prompt_registers_pending_job_without_inline_completion() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;
    let task = service
        .task()
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let jobs = service
        .task()
        .list_task_background_jobs(reply.task_id.clone())
        .await?;

    assert_eq!(reply.assistant_text, "");
    assert_eq!(reply.task_lifecycle_state, "PLANNED");
    assert_eq!(task.lifecycle_state, "PLANNED");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].lifecycle_state, "PENDING");
    Ok(())
}

#[tokio::test]
async fn scheduler_tick_completes_due_background_job() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;

    let ran = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let task = service
        .task()
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let transcript = service
        .session()
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(ran.executed_job_count, 1);
    assert_eq!(ran.failed_job_count, 0);
    assert_eq!(ran.claimed_job_count, 1);
    assert_eq!(ran.dead_lettered_count, 0);
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert!(transcript
        .items
        .iter()
        .any(|item| item.text == "stub-background: echoed hello world"));
    Ok(())
}

#[tokio::test]
async fn cancel_task_cancels_pending_background_job_before_scheduler_tick() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "background:echo do-not-run".to_owned(),
        )
        .await?;

    let canceled = service
        .task()
        .cancel_task(submitted.task_id.clone(), "operator canceled".to_owned())
        .await?;
    let jobs = service
        .task()
        .list_task_background_jobs(submitted.task_id.clone())
        .await?;
    let ran = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(jobs[0].lifecycle_state, "CANCELED");
    assert_eq!(ran.executed_job_count, 0);
    assert_eq!(ran.failed_job_count, 0);
    Ok(())
}

#[tokio::test]
async fn scheduler_tick_continues_after_failed_background_job() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let first = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "background:unsupported fail".to_owned(),
        )
        .await?;
    let second = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "background:echo still runs".to_owned(),
        )
        .await?;

    let ran = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let failed_task = service
        .task()
        .get_task(first.task_id)
        .await?
        .expect("failed task should exist");
    let completed_task = service
        .task()
        .get_task(second.task_id)
        .await?
        .expect("completed task should exist");

    assert_eq!(ran.executed_job_count, 2);
    assert_eq!(ran.failed_job_count, 1);
    assert_eq!(ran.claimed_job_count, 2);
    assert_eq!(ran.dead_lettered_count, 1);
    assert_eq!(failed_task.lifecycle_state, "FAILED");
    assert_eq!(completed_task.lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn background_job_task_transitions_are_visible_on_session_runtime_cursor() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;

    service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    let task_state_events: Vec<_> = events
        .iter()
        .filter(|event| event.event_kind == "TaskStateChanged")
        .collect();

    assert!(task_state_events.iter().any(|event| {
        event.payload_json.contains(&reply.task_id)
            && event.payload_json.contains("\"to_state\":\"EXECUTING\"")
    }));
    assert!(task_state_events.iter().any(|event| {
        event.payload_json.contains(&reply.task_id)
            && event.payload_json.contains("\"to_state\":\"COMPLETED\"")
    }));
    Ok(())
}

#[tokio::test]
async fn memory_evidence_ingest_queues_summary_job_with_chunk_ids() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "use a tool to echo hello".to_owned(),
        )
        .await?;

    let jobs = service
        .task()
        .list_task_background_jobs(submitted.task_id.clone())
        .await?;
    let summary_job = jobs
        .iter()
        .find(|job| job.job_type == "memory_evidence.summary")
        .expect("summary job should exist");

    assert_eq!(summary_job.lifecycle_state, "PENDING");
    assert!(summary_job.payload_json.contains("\"chunk_ids\""));
    assert!(summary_job.payload_json.contains("mev:"));
    assert!(summary_job.payload_json.contains("v0.5.3-m3-job-v1"));
    Ok(())
}

#[tokio::test]
async fn background_job_rescore_payload_references_chunk_ids_not_raw_transcript() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "use a tool to echo hello".to_owned(),
        )
        .await?;

    let jobs = service
        .task()
        .list_task_background_jobs(submitted.task_id.clone())
        .await?;
    let rescore_job = jobs
        .iter()
        .find(|job| job.job_type == "memory_evidence.rescore")
        .expect("rescore job should exist");

    assert!(rescore_job.payload_json.contains("\"chunk_ids\""));
    assert!(rescore_job.payload_json.contains("mev:"));
    assert!(!rescore_job
        .payload_json
        .contains("use a tool to echo hello"));
    assert!(!rescore_job.payload_json.contains("hello world"));
    Ok(())
}

#[tokio::test]
async fn archivist_and_threshold_sidecar_jobs_authorize_without_hijacking_session_task_or_transcript(
) -> Result<()> {
    let database_url = format!(
        "sqlite://{}/zen-agent-sidecar-isolation-{}.sqlite3",
        std::env::temp_dir().to_string_lossy().replace('\\', "/"),
        uuid::Uuid::new_v4()
    );
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&database_url)
        .with_memory_deposition_policy(threshold_policy_with_counts(1, 0, 0))
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "Decision: keep sidecar jobs isolated from user transcript".to_owned(),
        )
        .await?;

    let transcript_before = service
        .session()
        .get_session_transcript(started.session_id.clone())
        .await?;
    let events_before = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let assistant_completed_before = events_before
        .iter()
        .filter(|event| event.event_kind == "AssistantTurnCompleted")
        .count();
    let task_state_changed_before = events_before
        .iter()
        .filter(|event| event.event_kind == "TaskStateChanged")
        .count();

    // Tick 1: threshold_check runs and enqueues archivist.
    let check_tick = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    assert_eq!(check_tick.executed_job_count, 1);
    assert_eq!(check_tick.failed_job_count, 0);

    // Tick 2: archivist runs.
    let archivist_tick = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    assert_eq!(archivist_tick.executed_job_count, 1);
    assert_eq!(archivist_tick.failed_job_count, 0);

    let transcript_after = service
        .session()
        .get_session_transcript(started.session_id.clone())
        .await?;
    assert_eq!(
        transcript_after.items.len(),
        transcript_before.items.len(),
        "sidecar memory_deposition jobs must not inject fake items into user transcript"
    );
    assert!(
        transcript_after
            .items
            .iter()
            .all(|item| !item.text.is_empty()),
        "sidecar jobs must not inject empty AssistantTurnCompleted items"
    );

    let events_after = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let assistant_completed_after = events_after
        .iter()
        .filter(|event| event.event_kind == "AssistantTurnCompleted")
        .count();
    let task_state_changed_after = events_after
        .iter()
        .filter(|event| event.event_kind == "TaskStateChanged")
        .count();
    assert_eq!(
        assistant_completed_after, assistant_completed_before,
        "sidecar jobs must not emit fake AssistantTurnCompleted events"
    );
    assert_eq!(
        task_state_changed_after, task_state_changed_before,
        "sidecar jobs must not drive TaskRecord lifecycle transitions"
    );
    assert!(
        events_after
            .iter()
            .filter(|event| event.event_kind == "BackgroundJobStarted")
            .count()
            >= 2
    );
    assert!(
        events_after
            .iter()
            .filter(|event| event.event_kind == "BackgroundJobCompleted")
            .count()
            >= 2
    );

    // Now create a live WAITING_APPROVAL task and attach both an authorized and a
    // forged-workspace sidecar archivist job to it. Neither may hijack or fail it.
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo hello world".to_owned(),
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approval_id = waiting
        .approval_request_id
        .clone()
        .expect("pending approval");

    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
    use zen_agent_domain::{
        BackgroundJobId, BackgroundJobLifecycleState, BackgroundJobRecord, SessionId, TaskId,
    };
    use zen_agent_ports::BackgroundJobStorePort;
    let now = OffsetDateTime::now_utc();
    let authorized_job_id = BackgroundJobId(uuid::Uuid::new_v4());
    store
        .create_background_job(BackgroundJobRecord {
            background_job_id: authorized_job_id.clone(),
            task_id: TaskId(uuid::Uuid::parse_str(&waiting.task_id)?),
            session_id: SessionId(uuid::Uuid::parse_str(&started.session_id)?),
            job_type: "memory_deposition.archivist".to_owned(),
            payload_json: serde_json::json!({
                "schema_version": "v0.8.5-m3-threshold-archivist-v1",
                "workspace_id": started.workspace_id,
                "session_id": started.session_id,
                "trigger": "background",
            })
            .to_string(),
            due_at: now,
            lifecycle_state: BackgroundJobLifecycleState::Pending,
            output_json: None,
            last_error: None,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
        })
        .await?;
    let forged_job_id = BackgroundJobId(uuid::Uuid::new_v4());
    store
        .create_background_job(BackgroundJobRecord {
            background_job_id: forged_job_id.clone(),
            task_id: TaskId(uuid::Uuid::parse_str(&waiting.task_id)?),
            session_id: SessionId(uuid::Uuid::parse_str(&started.session_id)?),
            job_type: "memory_deposition.archivist".to_owned(),
            payload_json: serde_json::json!({
                "schema_version": "v0.8.5-m3-threshold-archivist-v1",
                "workspace_id": "forged-workspace",
                "session_id": started.session_id,
                "trigger": "background",
            })
            .to_string(),
            due_at: now,
            lifecycle_state: BackgroundJobLifecycleState::Pending,
            output_json: None,
            last_error: None,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
        })
        .await?;

    let sidecar_tick = service.task().run_due_background_jobs_once(now).await?;
    assert_eq!(sidecar_tick.executed_job_count, 2);
    assert_eq!(sidecar_tick.failed_job_count, 1);

    let authorized_job = store
        .get_background_job(&authorized_job_id)
        .await?
        .expect("authorized job");
    assert_eq!(
        authorized_job.lifecycle_state,
        BackgroundJobLifecycleState::Succeeded
    );
    let forged_job = store
        .get_background_job(&forged_job_id)
        .await?
        .expect("forged job");
    assert_eq!(
        forged_job.lifecycle_state,
        BackgroundJobLifecycleState::Failed
    );
    assert!(forged_job
        .last_error
        .as_deref()
        .unwrap_or("")
        .contains("team.execution.denied"));

    let task = service
        .task()
        .get_task(waiting.task_id.clone())
        .await?
        .expect("waiting task");
    assert_eq!(
        task.lifecycle_state, "WAITING_APPROVAL",
        "authorized or denied sidecar jobs must not hijack or fail a WAITING_APPROVAL task"
    );
    let approval = service
        .task()
        .get_approval_request(approval_id.clone())
        .await?
        .expect("approval");
    assert_eq!(approval.approval_state, "PENDING");

    let approved = service
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "ok".to_owned())
        .await?;
    assert_ne!(approved.task_lifecycle_state, "WAITING_APPROVAL");
    Ok(())
}
