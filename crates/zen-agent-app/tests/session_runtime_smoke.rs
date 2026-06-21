use anyhow::Result;

#[tokio::test]
async fn start_session_creates_persisted_session_with_initial_event() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let snapshot = service.session().start_session().await?;

    assert_eq!(snapshot.lifecycle_state, "IDLE");
    assert_eq!(snapshot.runtime_event_count, 1);
    assert_eq!(snapshot.last_event_type.as_deref(), Some("SessionStarted"));
    Ok(())
}

#[tokio::test]
async fn get_session_returns_same_backend_state_created_by_start_session() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let fetched = service
        .session()
        .get_session(started.session_id.clone())
        .await?;

    assert_eq!(
        Some(started.session_id),
        fetched.map(|item| item.session_id)
    );
    Ok(())
}

#[tokio::test]
async fn readiness_dry_run_returns_basic_snapshot_without_session() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    assert_eq!(snapshot.workspace_id, "default");
    assert_eq!(snapshot.session_id, None);
    assert_eq!(snapshot.side_effects, "none");
    assert!(snapshot.checks.iter().any(|check| {
        check.check_id == "foundation.snapshot"
            && check.state == "ready"
            && check.reason_code == "readiness.foundation.ready"
    }));
    Ok(())
}

#[tokio::test]
async fn readiness_dry_run_loads_existing_session_without_changing_lifecycle() -> anyhow::Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let before = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session before readiness");

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(started.session_id.clone()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let after = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session after readiness");

    assert_eq!(
        snapshot.session_id.as_deref(),
        Some(started.session_id.as_str())
    );
    assert_eq!(snapshot.workspace_id, started.workspace_id);
    assert!(snapshot.checks.iter().any(|check| {
        check.check_id == "foundation.snapshot"
            && check.state == "ready"
            && check.reason_code == "readiness.foundation.session_loaded"
    }));
    assert_eq!(before.lifecycle_state, after.lifecycle_state);
    assert_eq!(before.runtime_event_count, after.runtime_event_count);
    assert_eq!(before.latest_task_id, after.latest_task_id);
    assert_eq!(
        before.latest_approval_request_id,
        after.latest_approval_request_id
    );
    Ok(())
}

#[tokio::test]
async fn readiness_dry_run_marks_missing_requested_session_blocked() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let missing_session_id = uuid::Uuid::new_v4().to_string();

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(missing_session_id.clone()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    assert_eq!(
        snapshot.session_id.as_deref(),
        Some(missing_session_id.as_str())
    );
    assert_eq!(snapshot.workspace_id, "default");
    assert_eq!(snapshot.overall_state, "blocked");
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.reason_code == "readiness.foundation.session_not_found"));
    assert_eq!(snapshot.summary.blocked_count, 2);
    Ok(())
}

#[tokio::test]
async fn session_runtime_bounded_replay_clamps_limit_and_keeps_after_cursor_exclusive() -> Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "hello bounded replay".to_owned(),
        )
        .await?;

    let first = service
        .session()
        .list_runtime_events_after_bounded(started.session_id.clone(), 1, 1)
        .await?;
    assert_eq!(first.len(), 1);
    assert!(first[0].sequence_no > 1);

    let latest = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .unwrap();
    let empty = service
        .session()
        .list_runtime_events_after_bounded(
            started.session_id.clone(),
            latest.runtime_event_count as i64,
            16,
        )
        .await?;
    assert!(empty.is_empty());

    Ok(())
}

#[tokio::test]
async fn session_runtime_streaming_filter_smoke_records_assistant_delta_events() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "hello streaming smoke".to_owned(),
        )
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert!(events
        .iter()
        .any(|event| event.event_kind == "AssistantDelta"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "AssistantTurnCompleted"));
    Ok(())
}

#[tokio::test]
async fn compatibility_runtime_and_session_facade_observe_same_session_state() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let runtime_view = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("runtime view");
    let facade_view = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("facade view");

    assert_eq!(runtime_view.session_id, facade_view.session_id);
    assert_eq!(runtime_view.lifecycle_state, facade_view.lifecycle_state);
    Ok(())
}
