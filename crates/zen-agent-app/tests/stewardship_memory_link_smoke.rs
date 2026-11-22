use anyhow::Result;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    ChannelBindingReviewRequest, ChannelIngressRequest, CreateFollowUpRequest,
    CreateScheduleIntentRequest, CreateStewardshipGoalRequest, DraftFollowUpResumeRequest,
    ExecuteScheduledAutomationRunsRequest,
};
use zen_agent_domain::{
    ApprovalTtlPolicy, LearningIntent, LearningIntentId, LearningIntentKind,
    LearningIntentReviewState, LearningIntentRiskLabel, LearningIntentRouteTarget,
};
use zen_agent_ports::{LearningIntentStorePort, StewardshipStorePort};

#[tokio::test]
async fn completed_runtime_task_can_be_linked_to_goal_memory_without_changing_learning_truth(
) -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let prompt = service
        .session()
        .submit_prompt(session.session_id.clone(), "hello goal memory".to_owned())
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Remember useful work".to_owned(),
            success_criteria: "Use completed task as evidence.".to_owned(),
            stewardship_scope: "Observation only.".to_owned(),
        })
        .await?;
    let _follow_up = service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Review completed task".to_owned(),
        })
        .await?;

    let link = service
        .stewardship()
        .link_task_to_goal_memory(
            &goal.goal_id,
            &prompt.task_id,
            "completed task evidence".to_owned(),
        )
        .await?;
    assert_eq!(link.kind, "TASK");
    assert!(link.source_description.contains("completed task"));

    let links = service
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 10)
        .await?;
    assert!(links.iter().any(|item| item.kind == "TASK"));
    assert!(links.iter().any(|item| item.kind == "FOLLOW_UP_TASK"));

    let diagnostics = service
        .session()
        .inspect_session_diagnostics(&session.session_id)
        .await?;
    assert!(
        diagnostics.latest_experience_id.is_some()
            || diagnostics
                .runtime_events
                .iter()
                .any(|event| event.event_kind == "AssistantTurnCompleted")
    );
    Ok(())
}

#[tokio::test]
async fn terminal_task_auto_links_task_and_experience_to_active_goal() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Auto evidence".to_owned(),
            success_criteria: "Task and experience are linked.".to_owned(),
            stewardship_scope: "session task evidence".to_owned(),
        })
        .await?;
    let _follow_up = service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Keep this goal active".to_owned(),
        })
        .await?;

    let task = service
        .session()
        .submit_prompt(session.session_id.clone(), "hello goal memory".to_owned())
        .await?;

    let links = service
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 20)
        .await?;
    assert!(links
        .iter()
        .any(|link| link.kind == "TASK" && link.source_id == task.task_id));
    assert!(links.iter().any(|link| link.kind == "EXPERIENCE_RECORD"));

    let before = links.len();
    service
        .session()
        .inspect_session(session.session_id.clone(), 0, 16)
        .await?;
    let after = service
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 20)
        .await?
        .len();
    assert_eq!(before, after);
    Ok(())
}

#[tokio::test]
async fn profile_fact_update_auto_links_to_active_goal() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Profile evidence".to_owned(),
            success_criteria: "Profile fact is linked.".to_owned(),
            stewardship_scope: "profile evidence".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Use profile evidence".to_owned(),
        })
        .await?;

    service
        .session()
        .submit_prompt(
            session.session_id,
            "Please make concise plans for this workspace.".to_owned(),
        )
        .await?;

    let links = service
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 20)
        .await?;
    assert!(links.iter().any(|link| {
        link.kind == "PROFILE_FACT" && link.source_description.contains("Profile fact")
    }));
    Ok(())
}

#[tokio::test]
async fn active_skill_context_auto_links_to_active_goal() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;
    let mut candidates = service
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let accepted = service
        .learning()
        .accept_skill_candidate(
            candidates.remove(0).skill_candidate_id,
            "accepted for lifecycle import".to_owned(),
        )
        .await?
        .expect("accepted");
    let imported = service
        .learning()
        .import_skill_candidate(
            accepted.skill_candidate_id,
            "import accepted candidate".to_owned(),
        )
        .await?
        .expect("imported");
    service
        .learning()
        .activate_skill_version(
            imported.skill_registry_entry_id.clone(),
            imported.versions[0].skill_version_id.clone(),
        )
        .await?
        .expect("activated");
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Skill evidence".to_owned(),
            success_criteria: "Skill usage is linked.".to_owned(),
            stewardship_scope: "skill evidence".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Use skill evidence".to_owned(),
        })
        .await?;

    service
        .session()
        .submit_prompt(session.session_id, "hello lifecycle".to_owned())
        .await?;

    let links = service
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 20)
        .await?;
    assert!(links.iter().any(|link| {
        link.kind == "SKILL_VERSION"
            && link.source_id == imported.versions[0].skill_version_id
            && link.source_description.contains("Skill version")
    }));
    Ok(())
}

#[tokio::test]
async fn follow_up_lifecycle_auto_links_to_goal_memory() -> Result<()> {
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
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Follow-up evidence".to_owned(),
            success_criteria: "Follow-up and draft are linked.".to_owned(),
            stewardship_scope: "follow-up".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id,
            action_summary: "Draft a reply".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .manual_resume_follow_up(&follow_up.follow_up_task_id, "ready".to_owned())
        .await?;
    let draft = service
        .stewardship()
        .draft_resume_follow_up(DraftFollowUpResumeRequest {
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            operator_reason: "draft evidence".to_owned(),
        })
        .await?;

    let links = service
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 20)
        .await?;
    assert!(links.iter().any(|link| link.kind == "FOLLOW_UP_TASK"));
    assert!(links
        .iter()
        .any(|link| link.kind == "TASK" && link.source_id == draft.draft_task_id));
    Ok(())
}

#[tokio::test]
async fn channel_prompt_evidence_auto_links_to_goal_memory() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Channel evidence".to_owned(),
            success_criteria: "Channel prompt evidence is linked.".to_owned(),
            stewardship_scope: "channel evidence".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Use channel evidence".to_owned(),
        })
        .await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id),
            reason: "approve pilot sender".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "m4-channel-evidence-msg".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            text: "external message with channel evidence".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    let links = service
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 20)
        .await?;
    assert!(links.iter().any(|link| {
        link.kind == "CHANNEL_EVIDENCE"
            && link.source_description.contains("email.default")
            && link.source_description.contains("external message")
    }));
    Ok(())
}

#[tokio::test]
async fn learning_intent_route_auto_links_to_active_goal_memory() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Learning intent evidence".to_owned(),
            success_criteria: "Learning intent routes are linked.".to_owned(),
            stewardship_scope: "learning intent evidence".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Keep this goal active".to_owned(),
        })
        .await?;
    service
        .session()
        .submit_prompt(
            session.session_id,
            "remember that I prefer concise implementation plans".to_owned(),
        )
        .await?;
    let intent = service
        .learning()
        .list_learning_intents("default".to_owned(), Some("PENDING_REVIEW".to_owned()), 20)
        .await?
        .into_iter()
        .find(|intent| intent.source_goal_id.as_deref() == Some(goal.goal_id.as_str()))
        .expect("goal-sourced intent");
    let approved = service
        .learning()
        .review_learning_intent(
            intent.learning_intent_id,
            "APPROVED".to_owned(),
            "operator".to_owned(),
            "goal learning".to_owned(),
        )
        .await?
        .expect("approved");
    service
        .learning()
        .route_learning_intent(
            approved.learning_intent_id.clone(),
            "operator".to_owned(),
            "route with goal link".to_owned(),
        )
        .await?;

    let links = service
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 20)
        .await?;
    assert!(links.iter().any(|link| {
        link.kind == "LEARNING_INTENT" && link.source_id == approved.learning_intent_id
    }));
    Ok(())
}

#[test]
fn goal_summary_route_can_retry_after_a_link_write_failure() -> Result<()> {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| -> Result<()> {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(Box::pin(async {
                    let temp = tempfile::tempdir()?;
                    let database = temp.path().join("runtime");
                    let url = format!(
                        "sqlite://{}",
                        database.join("runtime-v0200.sqlite3").display()
                    );
                    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
                        &database,
                        ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
                    )
                    .await?;
                    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
                        .with_workspace_root(temp.path().to_path_buf())
                        .with_sqlite_runtime_state_store(store.clone())
                        .build()
                        .await?;
                    let goal = app
                        .stewardship()
                        .create_stewardship_goal(CreateStewardshipGoalRequest {
                            title: "Learning summary".to_owned(),
                            success_criteria: "Route with a persisted link".to_owned(),
                            stewardship_scope: "learning summary".to_owned(),
                        })
                        .await?;
                    let id = LearningIntentId(uuid::Uuid::new_v4());
                    let now = OffsetDateTime::now_utc();
                    let mut intent = LearningIntent::new(
                        id.clone(),
                        "default",
                        LearningIntentKind::GoalLearningSummary,
                        "Goal evidence summary",
                        80,
                        LearningIntentRiskLabel::Low,
                        "goal-summary:retry",
                        vec![],
                        None,
                        None,
                        Some(goal.goal_id.clone()),
                        now,
                    )?;
                    intent.approve(now)?;
                    store.upsert_learning_intent(intent).await?;
                    let external = sqlx::SqlitePool::connect(&url).await?;
                    sqlx::query(
                        "CREATE TRIGGER fail_goal_link BEFORE INSERT ON goal_memory_links
                         BEGIN SELECT RAISE(ABORT, 'test goal link write failed'); END",
                    )
                    .execute(&external)
                    .await?;

                    let learning = app.learning();
                    let route = || {
                        learning.route_learning_intent(
                            id.0.to_string(),
                            "operator".into(),
                            "route summary".into(),
                        )
                    };
                    let error = route().await.unwrap_err();
                    assert!(error.to_string().contains("test goal link write failed"));
                    let pending = store.get_learning_intent(&id).await?.unwrap();
                    assert_eq!(pending.review_state, LearningIntentReviewState::Approved);
                    assert!(pending.route_result.is_none());
                    assert!(app
                        .stewardship()
                        .list_goal_memory_links(&goal.goal_id, 20)
                        .await?
                        .is_empty());

                    sqlx::query("DROP TRIGGER fail_goal_link")
                        .execute(&external)
                        .await?;
                    route().await?.expect("retry routes the approved summary");
                    let routed = store.get_learning_intent(&id).await?.unwrap();
                    assert_eq!(routed.review_state, LearningIntentReviewState::Routed);
                    let result = routed.route_result.unwrap();
                    assert_eq!(result.target, LearningIntentRouteTarget::GoalMemoryLink);
                    assert_eq!(result.target_id.as_deref(), Some(goal.goal_id.as_str()));
                    let links = app
                        .stewardship()
                        .list_goal_memory_links(&goal.goal_id, 20)
                        .await?
                        .into_iter()
                        .filter(|link| link.kind == "LEARNING_INTENT")
                        .collect::<Vec<_>>();
                    assert_eq!(links.len(), 1);
                    assert_eq!(links[0].source_id, id.0.to_string());
                    external.close().await;
                    Ok(())
                }))
        })?
        .join()
        .expect("goal summary routing test panicked")
}

#[tokio::test]
async fn goal_memory_link_can_reference_memory_evidence_chunk() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    let goal = app
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Evidence goal".to_owned(),
            success_criteria: "Evidence chunks can be linked.".to_owned(),
            stewardship_scope: "memory evidence".to_owned(),
        })
        .await?;
    let chunk = app
        .memory()
        .ingest_memory_evidence_for_test(
            started.session_id.clone(),
            Some(goal.goal_id.clone()),
            "stable project constraint".to_owned(),
        )
        .await?;

    let link = app
        .stewardship()
        .link_memory_evidence_chunk_to_goal_memory(&goal.goal_id, &chunk.chunk_id)
        .await?;
    assert_eq!(link.kind, "MEMORY_EVIDENCE_CHUNK");
    assert_eq!(link.source_id, chunk.chunk_id);

    let links = app
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 20)
        .await?;
    assert!(links
        .iter()
        .any(|link| link.kind == "MEMORY_EVIDENCE_CHUNK"));
    Ok(())
}

#[tokio::test]
async fn scheduled_automation_run_creates_goal_memory_link_evidence() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduled-automation-link");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "OBSERVE_ONLY")
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Scheduled automation evidence".to_owned(),
            success_criteria: "Scheduled automation runs are linked.".to_owned(),
            stewardship_scope: "scheduled automation".to_owned(),
        })
        .await?;
    let intent = service
        .stewardship()
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC observe scheduled automation".to_owned(),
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
        .activate_schedule_intent(zen_agent_app::ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate scheduled automation".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&db_url, &activated.watch_trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    let links = service
        .stewardship()
        .list_goal_memory_links(&goal.goal_id, 20)
        .await?;
    assert!(links.iter().any(|link| {
        link.kind == "SCHEDULED_AUTOMATION_RUN"
            && link.source_description.contains("Scheduled automation run")
            && link.source_description.contains("OBSERVED")
    }));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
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
