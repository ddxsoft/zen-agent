#[path = "support/fixture_database.rs"]
mod fixture_database;
use fixture_database::fixture_database_url;
use anyhow::Result;
use time::{Duration, OffsetDateTime};
use tokio::{net::TcpListener, sync::oneshot};
use zen_agent_app::SchedulerRuntimeConfig;
use zen_agent_domain::{
    scheduled_action_identity, AutonomyLevel, BackgroundJobId, BackgroundJobLifecycleState,
    FollowUpTask, FollowUpTaskId, ScheduleIntent, ScheduleIntentId, ScheduleIntentRecurrence,
    ScheduleIntentTargetAction, ScheduledActionState, ScheduledAutomationRun,
    ScheduledAutomationRunId, ScheduledAutomationRunKind, ScheduledAutomationRunState,
    SchedulerExecutionState, SessionId, StewardshipGoal, StewardshipGoalId, WatchTrigger,
};
use zen_agent_ports::{
    BackgroundJobStorePort, RecurringTriggerOccurrenceReservationOutcome,
    RecurringTriggerOccurrenceReservationRequest, StewardshipStorePort,
};
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, StartSessionRequest, SubmitPromptRequest,
};

#[test]
fn resolved_scheduler_maps_once_into_validated_app_config() -> Result<()> {
    let resolved = zen_agent_service::config::default_scheduler_config();
    let runtime = SchedulerRuntimeConfig::try_from(&resolved)?;
    assert_eq!(runtime.enabled, resolved.enabled);
    assert_eq!(runtime.holder_id, resolved.holder_id);
    assert_eq!(
        runtime.background_jobs.batch_limit,
        resolved.background_jobs.batch_limit
    );
    assert_eq!(
        runtime.scheduled_automations.max_concurrency,
        resolved.stewardship.automations.max_concurrency
    );
    runtime.validate()?;
    Ok(())
}

#[tokio::test]
async fn enabled_service_automatically_executes_background_job() -> Result<()> {
    let root = std::env::temp_dir().join(format!(
        "zen-agent-m4-service-scheduler-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&root)?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.database_url = temp_sqlite_database_url("service-scheduler");
    config.scheduler.enabled = true;
    config.scheduler.background_jobs.enabled = true;
    config.scheduler.background_jobs.interval_ms = 20;
    config.scheduler.stewardship.enabled = false;
    let database_url = config.database_url.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    let mut client = connect_session_client(&endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let submitted = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id,
            prompt_text: "background:echo unattended".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();
    let job_id = BackgroundJobId(uuid::Uuid::parse_str(&submitted.background_job_id)?);
    let url = fixture_database_url(&database_url).await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let mut succeeded = false;
    for _ in 0..80 {
        if store
            .get_background_job(&job_id)
            .await?
            .is_some_and(|job| job.lifecycle_state == BackgroundJobLifecycleState::Succeeded)
        {
            succeeded = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    anyhow::ensure!(
        succeeded,
        "background job was not executed by service supervisor"
    );
    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn stewardship_switch_controls_unattended_automation() -> Result<()> {
    for (stewardship_enabled, expected_state) in [
        (false, ScheduledAutomationRunState::Pending),
        (true, ScheduledAutomationRunState::Observed),
    ] {
        let database_url = temp_sqlite_database_url(if stewardship_enabled {
            "stewardship-enabled"
        } else {
            "stewardship-disabled"
        });
        let url = fixture_database_url(&database_url).await?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
        let now = OffsetDateTime::now_utc();
        let run = seed_reserved_observe_run(&store, now).await?;
        let root =
            std::env::temp_dir().join(format!("zen-agent-m4-stewardship-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root)?;
        let layout = zen_agent_core::initialize_workspace_local_profile(&root)?;
        let mut config = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir),
        )?;
        config.database_url = database_url;
        config.scheduler.enabled = true;
        config.scheduler.background_jobs.enabled = false;
        config.scheduler.stewardship.enabled = stewardship_enabled;
        config.scheduler.stewardship.triggers.enabled = false;
        config.scheduler.stewardship.automations.enabled = true;
        config.scheduler.stewardship.automations.interval_ms = 20;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let server = tokio::spawn(async move {
            zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
                let _ = shutdown_rx.await;
            })
            .await
        });
        let _client = connect_session_client(&endpoint).await?;
        let mut state = ScheduledAutomationRunState::Pending;
        for _ in 0..40 {
            state = store
                .list_scheduled_automation_runs_for_goal(&run.goal_id, 10)
                .await?
                .into_iter()
                .find(|candidate| {
                    candidate.scheduled_automation_run_id == run.scheduled_automation_run_id
                })
                .expect("scheduled run")
                .state;
            if state == ScheduledAutomationRunState::Observed {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(state, expected_state);
        let _ = shutdown_tx.send(());
        server.await??;
    }
    Ok(())
}

#[tokio::test]
async fn two_services_share_one_scheduled_automation_owner() -> Result<()> {
    let database_url = temp_sqlite_database_url("two-service-owner");
    let url = fixture_database_url(&database_url).await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let run = seed_reserved_observe_run(&store, OffsetDateTime::now_utc()).await?;
    let mut shutdowns = Vec::new();
    let mut servers = Vec::new();

    for instance in 0..2 {
        let root = std::env::temp_dir().join(format!(
            "zen-agent-m4-two-service-{instance}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root)?;
        let layout = zen_agent_core::initialize_workspace_local_profile(&root)?;
        let mut config = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir),
        )?;
        config.database_url = database_url.clone();
        config.scheduler.enabled = true;
        config.scheduler.holder_id = format!("m4-service-{instance}");
        config.scheduler.background_jobs.enabled = false;
        config.scheduler.stewardship.enabled = true;
        config.scheduler.stewardship.triggers.enabled = false;
        config.scheduler.stewardship.automations.enabled = true;
        config.scheduler.stewardship.automations.interval_ms = 20;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        servers.push(tokio::spawn(async move {
            zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
                let _ = shutdown_rx.await;
            })
            .await
        }));
        shutdowns.push(shutdown_tx);
        let _client = connect_session_client(&endpoint).await?;
    }

    let mut observed = false;
    for _ in 0..80 {
        observed = store
            .list_scheduled_automation_runs_for_goal(&run.goal_id, 10)
            .await?
            .into_iter()
            .any(|candidate| {
                candidate.scheduled_automation_run_id == run.scheduled_automation_run_id
                    && candidate.state == ScheduledAutomationRunState::Observed
            });
        if observed {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    anyhow::ensure!(observed, "shared scheduled automation did not complete");
    let runs = store
        .list_scheduled_automation_runs_for_goal(&run.goal_id, 10)
        .await?;
    assert_eq!(runs.len(), 1);
    let execution = store
        .get_scheduled_automation_execution(&run.scheduled_automation_run_id)
        .await?
        .expect("scheduled execution");
    assert_eq!(execution.attempt_count, 1);
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::Succeeded
    );
    assert_eq!(execution.action_state, ScheduledActionState::Completed);
    assert_eq!(
        execution.action_identity,
        scheduled_action_identity(
            &run.scheduled_automation_run_id,
            &ScheduledAutomationRunKind::ObserveOnly
        )
    );

    for shutdown in shutdowns {
        let _ = shutdown.send(());
    }
    for server in servers {
        server.await??;
    }
    Ok(())
}

async fn connect_session_client(
    endpoint: &str,
) -> Result<SessionControlClient<tonic::transport::Channel>> {
    for _ in 0..40 {
        if let Ok(client) = SessionControlClient::connect(endpoint.to_owned()).await {
            return Ok(client);
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    anyhow::bail!("service did not start")
}

fn temp_sqlite_database_url(name: &str) -> String {
    let path =
        std::env::temp_dir().join(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

async fn seed_reserved_observe_run(
    store: &zen_agent_adapters::SqliteRuntimeStateStore,
    now: OffsetDateTime,
) -> Result<ScheduledAutomationRun> {
    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(uuid::Uuid::new_v4()),
            "default",
            "Unattended automation",
            "Observe once",
            "schedule",
            now,
        ))
        .await?;
    let follow_up = store
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(uuid::Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(uuid::Uuid::new_v4()),
            "observe scheduled action",
            now,
        ))
        .await?;
    let intent = store
        .upsert_schedule_intent(ScheduleIntent::new(
            ScheduleIntentId(uuid::Uuid::new_v4()),
            "default",
            Some(goal.goal_id.clone()),
            "",
            "observe scheduled action",
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now + Duration::days(1),
            ScheduleIntentTargetAction::ObserveOnly,
            None,
            vec![],
            AutonomyLevel::ObserveOnly,
            "daily observe",
            "ALLOW",
            now,
        ))
        .await?;
    let trigger = store
        .upsert_watch_trigger(WatchTrigger::recurring_time_due(
            uuid::Uuid::new_v4(),
            goal.goal_id.clone(),
            follow_up.follow_up_task_id.clone(),
            intent.schedule_intent_id.clone(),
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now,
            now,
        ))
        .await?;
    let run = ScheduledAutomationRun {
        scheduled_automation_run_id: ScheduledAutomationRunId(uuid::Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        goal_id: goal.goal_id,
        follow_up_task_id: follow_up.follow_up_task_id,
        watch_trigger_id: trigger.watch_trigger_id.clone(),
        origin_schedule_intent_id: Some(intent.schedule_intent_id),
        trigger_run_count: 1,
        kind: ScheduledAutomationRunKind::ObserveOnly,
        state: ScheduledAutomationRunState::Pending,
        dedupe_key: format!("WATCH_TRIGGER:{}:RUN:1", trigger.watch_trigger_id.0),
        action_summary: "observe scheduled action".to_owned(),
        autonomy_level: "OBSERVE_ONLY".to_owned(),
        autonomy_decision_kind: "PENDING".to_owned(),
        scheduler_gate_policy: "NORMAL".to_owned(),
        scheduler_gate_reason: "UNKNOWN".to_owned(),
        prompt_guard_verdict: "ALLOW".to_owned(),
        approval_request_id: None,
        delivery_attempt_id: None,
        tool_call_id: None,
        draft_task_id: None,
        audit_event_id: None,
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        created_at: now,
        updated_at: now,
    };
    let outcome = store
        .reserve_recurring_trigger_occurrence(RecurringTriggerOccurrenceReservationRequest {
            watch_trigger_id: trigger.watch_trigger_id,
            expected_run_count: 0,
            occurrence_due_at: now,
            next_due_at: now + Duration::days(1),
            fired_at: now,
            fire_reason: "recurring TIME trigger fired".to_owned(),
            degraded_reason: String::new(),
            reservation: run.clone(),
        })
        .await?;
    assert!(matches!(
        outcome,
        RecurringTriggerOccurrenceReservationOutcome::Reserved { .. }
    ));
    Ok(run)
}
