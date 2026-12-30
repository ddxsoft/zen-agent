use anyhow::Result;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    ActivateScheduleIntentRequest, CreateFollowUpRequest, CreateScheduleIntentRequest,
    CreateStewardshipGoalRequest, CreateWatchTriggerRequest, ExecuteScheduledAutomationRunsRequest,
    RespondApprovalOptions,
};
use zen_agent_domain::{TaskGraphPropagationPolicy, TaskLifecycleState};
use zen_agent_ports::StewardshipStorePort;

#[tokio::test]
async fn submit_prompt_creates_completed_task_and_links_it_to_session() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .task()
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let task_events = service
        .task()
        .list_task_events(reply.task_id.clone())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert_eq!(task.latest_approval_request_id, None);
    assert_eq!(task.latest_background_job_id, None);
    assert_eq!(
        session.latest_task_id.as_deref(),
        Some(reply.task_id.as_str())
    );
    assert_eq!(
        task_events
            .iter()
            .map(|event| event.event_kind.as_str())
            .collect::<Vec<_>>(),
        vec![
            "TaskCreated",
            "TaskTransitioned",
            "TaskTransitioned",
            "TaskTransitioned"
        ]
    );
    Ok(())
}

#[tokio::test]
async fn list_tasks_returns_cross_session_snapshots_in_reverse_created_order() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let first = service.session().start_session().await?;
    let second = service.session().start_session().await?;
    let older = service
        .session()
        .submit_prompt(first.session_id.clone(), "hello from first".to_owned())
        .await?;
    let newer = service
        .session()
        .submit_prompt(second.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;

    let tasks = service.task().list_tasks().await?;

    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].task_id, newer.task_id);
    assert_eq!(tasks[0].lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(tasks[1].task_id, older.task_id);
    assert_eq!(tasks[1].lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn list_task_events_after_returns_incremental_task_deltas() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;

    let deltas = service
        .task()
        .list_task_events_after(submitted.task_id.clone(), 1)
        .await?;

    assert_eq!(deltas.len(), 3);
    assert_eq!(deltas[0].event_kind, "TaskTransitioned");
    Ok(())
}

#[tokio::test]
async fn task_graph_static_snapshot_treats_unlinked_task_as_root() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(started.session_id, "root graph task".to_owned())
        .await?;

    let graph = service
        .task()
        .inspect_static_task_graph(submitted.task_id.clone())
        .await?;

    assert_eq!(graph.root_task_id, submitted.task_id);
    assert_eq!(graph.parent_task_id, None);
    assert_eq!(graph.child_count, 0);
    assert_eq!(graph.relationship_kind, "root");
    assert_eq!(graph.graph_depth, 0);
    assert_eq!(graph.redaction_marker, "names_only");
    Ok(())
}

#[tokio::test]
async fn task_graph_static_snapshot_lists_child_edges_from_service_store() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let parent_session = service.session().start_session().await?;
    let child_session = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(parent_session.session_id, "parent graph task".to_owned())
        .await?;
    let child = service
        .session()
        .submit_prompt(child_session.session_id, "child graph task".to_owned())
        .await?;

    service
        .task()
        .record_static_task_graph_edge_for_test(
            parent.task_id.clone(),
            child.task_id.clone(),
            "operator test".to_owned(),
        )
        .await?;

    let graph = service
        .task()
        .inspect_static_task_graph(parent.task_id.clone())
        .await?;

    assert_eq!(graph.root_task_id, parent.task_id);
    assert_eq!(graph.child_count, 1);
    assert_eq!(graph.children[0].task_id, child.task_id);
    assert_eq!(graph.children[0].relationship_kind, "delegated_subtask");
    assert_eq!(graph.children[0].propagation_policy, "no_auto_cancel");
    Ok(())
}

#[tokio::test]
async fn task_graph_progress_aggregates_child_states() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let parent_session = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(parent_session.session_id, "parent graph task".to_owned())
        .await?;

    let queued_plan = service
        .task()
        .create_delegated_task_plan_for_test(
            parent.task_id.clone(),
            "queued child goal".to_owned(),
            vec!["core".to_owned()],
            vec!["workspace_read".to_owned()],
            1,
            "parent_or_stricter".to_owned(),
            "operator queued child".to_owned(),
        )
        .await?;
    service
        .task()
        .approve_delegated_task_plan_for_test(
            queued_plan.plan_id,
            "approved queued child".to_owned(),
        )
        .await?;

    let completed_session = service.session().start_session().await?;
    let completed_child = service
        .session()
        .submit_prompt(completed_session.session_id, "completed child".to_owned())
        .await?;
    service
        .task()
        .record_static_task_graph_edge_for_test(
            parent.task_id.clone(),
            completed_child.task_id.clone(),
            "operator completed child".to_owned(),
        )
        .await?;

    let waiting_session = service.session().start_session().await?;
    let waiting_child = service
        .session()
        .submit_prompt(
            waiting_session.session_id,
            "approval:deploy child".to_owned(),
        )
        .await?;
    service
        .task()
        .record_static_task_graph_edge_for_test(
            parent.task_id.clone(),
            waiting_child.task_id.clone(),
            "operator waiting child".to_owned(),
        )
        .await?;

    let failed_session = service.session().start_session().await?;
    let failed_child = service
        .session()
        .submit_prompt(failed_session.session_id, "failed child".to_owned())
        .await?;
    service
        .task()
        .set_task_lifecycle_for_test(failed_child.task_id.clone(), TaskLifecycleState::Failed)
        .await?;
    service
        .task()
        .record_static_task_graph_edge_for_test(
            parent.task_id.clone(),
            failed_child.task_id.clone(),
            "operator failed child".to_owned(),
        )
        .await?;

    let graph = service
        .task()
        .inspect_task_graph_diagnostics(parent.task_id.clone())
        .await?;
    let listed = service.task().list_task_graph_diagnostics(10).await?;

    assert_eq!(graph.root_task_id, parent.task_id);
    assert_eq!(graph.child_count, 4);
    assert_eq!(graph.running_child_count, 1);
    assert_eq!(graph.completed_child_count, 1);
    assert_eq!(graph.failed_child_count, 1);
    assert_eq!(graph.canceled_child_count, 0);
    assert_eq!(graph.waiting_approval_child_count, 1);
    assert_eq!(graph.progress_state, "child_failed");
    assert_eq!(graph.parent_propagation_state, "parent_resumable");
    assert_eq!(graph.resume_readiness, "ready");
    assert_eq!(
        graph.latest_child_failure.as_deref(),
        Some(failed_child.task_id.as_str())
    );
    assert_eq!(
        graph.latest_child_approval.as_deref(),
        Some(waiting_child.task_id.as_str())
    );
    assert_eq!(graph.redaction_marker, "names_only");
    assert!(graph
        .children
        .iter()
        .any(|child| child.progress_state == "children_running"));
    assert!(graph
        .children
        .iter()
        .any(|child| child.progress_state == "all_children_completed"));
    assert!(graph
        .children
        .iter()
        .any(|child| child.progress_state == "children_waiting_approval"));
    assert!(graph
        .children
        .iter()
        .any(|child| child.progress_state == "child_failed"));
    assert!(listed
        .iter()
        .any(|snapshot| snapshot.inspected_task_id == parent.task_id));
    Ok(())
}

#[tokio::test]
async fn delegated_task_plan_rejects_cross_workspace_or_widened_scope() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(started.session_id, "parent task".to_owned())
        .await?;

    let err = service
        .task()
        .create_delegated_task_plan_for_test(
            parent.task_id,
            "child goal".to_owned(),
            vec!["core".to_owned(), "shell".to_owned()],
            vec!["workspace_read".to_owned(), "shell_command".to_owned()],
            999,
            "weaker_than_parent".to_owned(),
            "operator requested unsafe child".to_owned(),
        )
        .await
        .expect_err("widened delegated scope must fail");

    assert!(err
        .to_string()
        .contains("delegated task scope cannot widen"));
    Ok(())
}

#[tokio::test]
async fn delegated_task_plan_rejection_does_not_create_child_edge() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(started.session_id, "parent task".to_owned())
        .await?;

    let plan = service
        .task()
        .create_delegated_task_plan_for_test(
            parent.task_id.clone(),
            "child goal".to_owned(),
            vec!["core".to_owned()],
            vec!["workspace_read".to_owned()],
            1,
            "parent_or_stricter".to_owned(),
            "operator requested child".to_owned(),
        )
        .await?;
    let rejected = service
        .task()
        .reject_delegated_task_plan_for_test(plan.plan_id.clone(), "not needed".to_owned())
        .await?;

    let graph = service
        .task()
        .inspect_static_task_graph(parent.task_id)
        .await?;
    assert_eq!(rejected.state, "rejected");
    assert_eq!(rejected.child_task_id, None);
    assert_eq!(graph.child_count, 0);
    Ok(())
}

#[tokio::test]
async fn delegated_task_plan_approval_creates_child_task_and_graph_edge() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(started.session_id, "parent task".to_owned())
        .await?;

    let plan = service
        .task()
        .create_delegated_task_plan_for_test(
            parent.task_id.clone(),
            "child goal".to_owned(),
            vec!["core".to_owned()],
            vec!["workspace_read".to_owned()],
            1,
            "parent_or_stricter".to_owned(),
            "operator requested child".to_owned(),
        )
        .await?;
    let tasks = service.task();
    let (first, second) = tokio::join!(
        tasks.approve_delegated_task_plan(plan.plan_id.clone(), "approved bounded child".into()),
        tasks.approve_delegated_task_plan(plan.plan_id.clone(), "second operator".into()),
    );
    assert_ne!(first.is_ok(), second.is_ok(), "only one decision may create a child");
    let loser = first.as_ref().err().or_else(|| second.as_ref().err()).unwrap();
    assert_eq!(loser.to_string(), "delegated task plan is already reviewed");
    let approved = first.or(second)?;

    let child_task_id = approved.child_task_id.clone().expect("child task id");
    let child = service
        .task()
        .get_task(child_task_id)
        .await?
        .expect("child task exists");
    let graph = service
        .task()
        .inspect_static_task_graph(parent.task_id)
        .await?;

    assert_eq!(approved.state, "approved");
    assert_eq!(child.lifecycle_state, "QUEUED");
    assert_eq!(graph.child_count, 1);
    assert_eq!(graph.children[0].relationship_kind, "delegated_subtask");
    Ok(())
}

#[tokio::test]
async fn scheduled_graph_handoff_records_bounded_evidence_without_child_scope_widening(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("m3-graph-handoff");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "OBSERVE_ONLY")
        .await?;
    let parent_session = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(
            parent_session.session_id.clone(),
            "parent scheduled graph".to_owned(),
        )
        .await?;
    let plan = service
        .task()
        .create_delegated_task_plan_for_test(
            parent.task_id.clone(),
            "bounded child".to_owned(),
            vec!["core".to_owned()],
            vec!["workspace_read".to_owned()],
            1,
            "parent_or_stricter".to_owned(),
            "operator requested bounded child".to_owned(),
        )
        .await?;
    let approved = service
        .task()
        .approve_delegated_task_plan_for_test(
            plan.plan_id.clone(),
            "approved bounded child".to_owned(),
        )
        .await?;
    let before_graph = service
        .task()
        .inspect_static_task_graph(parent.task_id.clone())
        .await?;
    assert_eq!(before_graph.child_count, 1);

    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Scheduled graph evidence".to_owned(),
            success_criteria: "records bounded handoff evidence".to_owned(),
            stewardship_scope: "task graph".to_owned(),
        })
        .await?;
    let intent = service
        .stewardship()
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC observe parent graph".to_owned(),
            target_channel_id: None,
            allowed_tools: vec![],
            required_autonomy_level: "OBSERVE_ONLY".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?
        .expect("approved");
    let activated = service
        .stewardship()
        .activate_schedule_intent(ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate graph evidence schedule".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&db_url, &activated.watch_trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;
    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.observed_count, 1);
    let runs = service
        .stewardship()
        .list_scheduled_automation_runs_for_goal(&goal.goal_id, 10)
        .await?;
    assert_eq!(runs.len(), 1);
    assert!(runs[0]
        .graph_evidence_pointer
        .starts_with("SCHEDULED_GRAPH_HANDOFF:"));
    let after_graph = service
        .task()
        .inspect_static_task_graph(parent.task_id)
        .await?;
    assert_eq!(after_graph.child_count, 1);
    assert_eq!(approved.scope.allowed_toolsets, vec!["core"]);
    assert_eq!(approved.scope.sandbox_capabilities, vec!["workspace_read"]);
    assert_eq!(approved.scope.approval_posture, "parent_or_stricter");
    Ok(())
}

#[tokio::test]
async fn task_graph_cancel_preserves_child_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let parent_session = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(parent_session.session_id, "cancel graph parent".to_owned())
        .await?;
    let child_session = service.session().start_session().await?;
    let child = service
        .session()
        .submit_prompt(
            child_session.session_id,
            "approval:cancelable child".to_owned(),
        )
        .await?;
    service
        .task()
        .record_task_graph_edge_with_policy_for_test(
            parent.task_id.clone(),
            child.task_id.clone(),
            "operator cancel policy child".to_owned(),
            TaskGraphPropagationPolicy::CancelChildrenOnParentCancel,
        )
        .await?;

    let canceled_graph = service
        .task()
        .cancel_task_graph_for_test(parent.task_id.clone(), "operator canceled graph".to_owned())
        .await?;
    let child_after_cancel = service
        .task()
        .get_task(child.task_id.clone())
        .await?
        .expect("child task remains");
    let inspected_again = service
        .task()
        .inspect_task_graph_diagnostics(parent.task_id)
        .await?;

    assert_eq!(child_after_cancel.lifecycle_state, "CANCELED");
    assert_eq!(canceled_graph.child_count, 1);
    assert_eq!(canceled_graph.canceled_child_count, 1);
    assert_eq!(canceled_graph.progress_state, "child_canceled");
    assert_eq!(canceled_graph.children[0].task_id, child.task_id);
    assert_eq!(inspected_again.child_count, 1);
    assert_eq!(inspected_again.children[0].progress_state, "child_canceled");
    assert_eq!(inspected_again.redaction_marker, "names_only");
    Ok(())
}

#[tokio::test]
async fn task_graph_parent_cancel_respects_no_auto_cancel_policy() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let parent_session = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(
            parent_session.session_id,
            "approval:cancel parent only".to_owned(),
        )
        .await?;
    let child_session = service.session().start_session().await?;
    let child = service
        .session()
        .submit_prompt(
            child_session.session_id,
            "approval:no auto cancel child".to_owned(),
        )
        .await?;
    service
        .task()
        .record_task_graph_edge_with_policy_for_test(
            parent.task_id.clone(),
            child.task_id.clone(),
            "operator no auto cancel child".to_owned(),
            TaskGraphPropagationPolicy::NoAutoCancel,
        )
        .await?;

    service
        .task()
        .cancel_task(
            parent.task_id.clone(),
            "operator canceled parent".to_owned(),
        )
        .await?;

    let child_after_parent_cancel = service
        .task()
        .get_task(child.task_id.clone())
        .await?
        .expect("child task remains");
    let graph = service
        .task()
        .inspect_task_graph_diagnostics(parent.task_id)
        .await?;

    assert_eq!(
        child_after_parent_cancel.lifecycle_state,
        "WAITING_APPROVAL"
    );
    assert_eq!(graph.child_count, 1);
    assert_eq!(graph.waiting_approval_child_count, 1);
    assert_eq!(graph.children[0].task_id, child.task_id);
    Ok(())
}

#[tokio::test]
async fn delegated_plan_scope_uses_names_only_redaction_marker() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(started.session_id, "parent task".to_owned())
        .await?;

    let plan = service
        .task()
        .create_delegated_task_plan_for_test(
            parent.task_id,
            "child goal".to_owned(),
            vec!["core".to_owned()],
            vec!["workspace_read".to_owned()],
            1,
            "parent_or_stricter".to_owned(),
            "operator requested redacted child".to_owned(),
        )
        .await?;

    assert_eq!(plan.redaction_marker, "names_only");
    assert_eq!(plan.scope.redaction_marker, "names_only");
    assert!(!format!("{plan:?}").contains("sk-"));
    assert!(!format!("{plan:?}").to_ascii_lowercase().contains("bearer "));
    Ok(())
}

#[tokio::test]
async fn task_transitions_are_visible_on_session_runtime_event_cursor() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    let task_state_events: Vec<_> = events
        .iter()
        .filter(|event| event.event_kind == "TaskStateChanged")
        .collect();

    assert!(task_state_events.len() >= 2);
    assert!(task_state_events.iter().any(|event| {
        event.payload_json.contains(&reply.task_id)
            && event.payload_json.contains("\"to_state\":\"COMPLETED\"")
    }));
    Ok(())
}

#[tokio::test]
async fn task_outcome_trigger_does_not_create_new_task_or_delivery_or_autonomy_action() -> Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"task-trigger-no-action.txt\",\"content\":\"ok\"}"
                .to_owned(),
        )
        .await?;

    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Task outcome only".to_owned(),
            success_criteria: "follow-up becomes ready".to_owned(),
            stewardship_scope: "task".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: started.session_id,
            action_summary: "observe task completion".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_watch_trigger(CreateWatchTriggerRequest {
            goal_id: goal.goal_id,
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            kind: "TASK_OUTCOME".to_owned(),
            due_at: None,
            channel_adapter_id: None,
            external_thread_id: None,
            task_id: Some(waiting.task_id.clone()),
        })
        .await?;

    let approval_id = waiting.approval_request_id.expect("approval request");
    service
        .task()
        .respond_approval_with_options(
            approval_id,
            "approve".to_owned(),
            "complete source task".to_owned(),
            RespondApprovalOptions {
                remember_for_profile: false,
                ..RespondApprovalOptions::default()
            },
        )
        .await?;

    let tasks = service.task().list_tasks().await?;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task_id, waiting.task_id);

    let deliveries = service.channel().list_channel_delivery_attempts(10).await?;
    assert!(deliveries.is_empty());
    assert!(service
        .autonomy()
        .list_autonomy_audit_events("default", 10)
        .await?
        .is_empty());

    let ready = service.stewardship().list_ready_follow_ups(10).await?;
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].follow_up_task_id, follow_up.follow_up_task_id);
    Ok(())
}

#[tokio::test]
async fn channel_task_diagnostics_include_source_channel_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .channel()
        .approve_channel_binding(zen_agent_app::ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve pilot sender".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let accepted = service
        .channel()
        .submit_channel_ingress(zen_agent_app::ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "diag-m2-msg".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            text: "diagnose channel source".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    let diagnostics = service.task().inspect_task(accepted.task_id, 0, 50).await?;
    let evidence = diagnostics
        .channel_prompt_evidence
        .expect("channel source evidence");
    assert_eq!(evidence.adapter_id, "email.default");
    assert_eq!(evidence.external_message_id, "diag-m2-msg");
    assert_eq!(evidence.external_thread_id, "subject:v0.5.2-pilot");
    assert_eq!(evidence.binding_state, "ACTIVE");
    Ok(())
}

#[tokio::test]
async fn plain_prompt_task_diagnostics_have_no_channel_source_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(started.session_id, "plain prompt".to_owned())
        .await?;

    let diagnostics = service
        .task()
        .inspect_task(submitted.task_id, 0, 50)
        .await?;
    assert!(diagnostics.channel_prompt_evidence.is_none());
    Ok(())
}

#[tokio::test]
async fn draft_task_diagnostics_include_followup_resume_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "DRAFT_ONLY")
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Diagnostics".to_owned(),
            success_criteria: "draft evidence".to_owned(),
            stewardship_scope: "draft".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(zen_agent_app::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id,
            action_summary: "diagnostic draft".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .manual_resume_follow_up(&follow_up.follow_up_task_id, "ready".to_owned())
        .await?;
    let draft = service
        .stewardship()
        .draft_resume_follow_up(zen_agent_app::DraftFollowUpResumeRequest {
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            operator_reason: "inspect evidence".to_owned(),
        })
        .await?;

    let diagnostics = service
        .task()
        .inspect_task(draft.draft_task_id, 0, 50)
        .await?;
    let evidence = diagnostics.draft_follow_up_resume.expect("draft evidence");
    assert_eq!(evidence.follow_up_task_id, follow_up.follow_up_task_id);
    assert_eq!(evidence.goal_id, goal.goal_id);
    assert_eq!(evidence.status, "DRAFT_CREATED");
    Ok(())
}

async fn force_recurring_trigger_due(db_url: &str, trigger_id: &str) -> Result<OffsetDateTime> {
    let store = SqliteRuntimeStateStore::connect(db_url).await?;
    let mut trigger = store
        .get_watch_trigger(&zen_agent_domain::WatchTriggerId(uuid::Uuid::parse_str(
            trigger_id,
        )?))
        .await?
        .expect("trigger");
    let due = OffsetDateTime::now_utc() - Duration::minutes(5);
    trigger.due_at = Some(due);
    trigger.next_due_at = Some(due);
    store.upsert_watch_trigger(trigger).await?;
    Ok(due)
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
