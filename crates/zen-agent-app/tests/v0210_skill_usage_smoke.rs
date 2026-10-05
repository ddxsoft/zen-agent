use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
    SessionRecord, TaskId, TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{
    RuntimeEventStorePort, SessionStorePort, SkillTurnEvidenceQuery, TaskStorePort,
};

#[tokio::test]
async fn daily_use_same_identity_does_not_prepare_another_confirmation() -> Result<()> {
    use zen_agent_app::{
        AttachSessionSkillDirectRequest, PrepareSkillUseRequest, RuntimeBuilder,
        SessionSkillOperatorSource, SkillUseOutcome,
    };
    let app = RuntimeBuilder::sqlite_defaults()
        .with_skill_daily_use_ui_enabled(true)
        .build()
        .await?;
    let session = app.session().start_session().await?;
    app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
        session_id: session.session_id.clone(),
        skill_name: "skill.safe-execution".into(),
        expected_revision: 0,
        operator_source: SessionSkillOperatorSource::Api,
    })
    .await?;
    let review = app
        .prepare_skill_use_for_test(PrepareSkillUseRequest {
            session_id: session.session_id,
            skill_name: "skill.safe-execution".into(),
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await?;
    assert_eq!(review.outcome, SkillUseOutcome::AlreadyAttached);
    assert!(
        review.proposal_id.is_none(),
        "same confirmed identity should need no new confirmation"
    );
    Ok(())
}

#[tokio::test]
async fn daily_use_reports_missing_dependency_as_setup_and_warn_before_confirmation() -> Result<()>
{
    use zen_agent_app::{RuntimeBuilder, SkillUseOutcome};
    let temp = tempfile::tempdir()?;
    for (name, condition) in [
        ("missing", "requires_tools: [v0210.absent]\n"),
        ("warning", ""),
    ] {
        let package = temp.path().join("skills").join(name);
        std::fs::create_dir_all(&package)?;
        std::fs::write(package.join("SKILL.md"), format!("---\nname: skill.{name}\ndescription: dependency fixture\nversion: 1.0.0\ncategory: test\n{condition}---\nSafe instructions.\n"))?;
    }
    let scripts = temp.path().join("skills/warning/scripts");
    std::fs::create_dir_all(&scripts)?;
    std::fs::write(scripts.join("run.sh"), "echo fixture\n")?;
    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(
        temp.path().join("profile"),
        temp.path().join("skills"),
    );
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url("sqlite::memory:")
        .with_workspace_root(temp.path().to_path_buf())
        .with_skill_daily_use_ui_enabled(true)
        .build_with_chat_model_and_extension_catalog(zen_agent_adapters::StubChatModel, catalog)
        .await?;
    let session = app.session().start_session().await?;
    let missing = app
        .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.missing"))
        .await?;
    assert_eq!(missing.outcome, SkillUseOutcome::SetupRequired);
    assert!(missing.proposal_id.is_none());
    assert!(missing
        .missing_requirement_names
        .iter()
        .any(|name| name == "v0210.absent"));
    let warning = app
        .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.warning"))
        .await?;
    assert_eq!(warning.outcome, SkillUseOutcome::ConfirmationRequired);
    assert!(!warning.warnings.is_empty());
    assert_eq!(
        app.confirm_skill_use_for_test(daily_confirm(&warning))
            .await?
            .outcome,
        SkillUseOutcome::Attached
    );
    let tools = app.list_visible_tools_for_model().await?;
    assert!(!tools.iter().any(
        |tool| tool.name.to_ascii_lowercase().contains("confirm_skill_use")
            || tool.name.to_ascii_lowercase().contains("prepare_skill_use")
    ));
    Ok(())
}

fn daily_prepare(session_id: &str, skill_name: &str) -> zen_agent_app::PrepareSkillUseRequest {
    zen_agent_app::PrepareSkillUseRequest {
        session_id: session_id.into(),
        skill_name: skill_name.into(),
        operator_source: zen_agent_app::SessionSkillOperatorSource::Api,
    }
}

fn daily_confirm(
    review: &zen_agent_app::SkillUseReviewSnapshot,
) -> zen_agent_app::ConfirmSkillUseRequest {
    zen_agent_app::ConfirmSkillUseRequest {
        session_id: review.session_id.clone(),
        skill_name: review.skill_name.clone(),
        proposal_id: review.proposal_id.clone().expect("confirmable proposal"),
        expected_revision: review.expected_revision,
        operator_source: zen_agent_app::SessionSkillOperatorSource::Api,
    }
}

#[tokio::test]
async fn daily_use_confirms_once_and_same_identity_is_idempotent() -> Result<()> {
    use zen_agent_app::{GetSessionSkillStateRequest, RuntimeBuilder, SkillUseOutcome};
    let app = RuntimeBuilder::sqlite_defaults()
        .with_skill_daily_use_ui_enabled(true)
        .build()
        .await?;
    let session = app.session().start_session().await?;
    let request = daily_prepare(&session.session_id, "skill.safe-execution");
    let review = app.extensions().prepare_skill_use(request.clone()).await?;
    assert_eq!(review.outcome, SkillUseOutcome::ConfirmationRequired);
    let before = app
        .get_session_skill_state_for_test(GetSessionSkillStateRequest {
            session_id: session.session_id.clone(),
        })
        .await?;
    assert_eq!(before.revision(), 0);
    assert!(before.active().is_empty());
    assert_eq!(before.pending().len(), 1);
    let accepted = app
        .extensions()
        .confirm_skill_use(daily_confirm(&review))
        .await?;
    assert_eq!(accepted.outcome, SkillUseOutcome::Attached);
    assert_eq!(accepted.state.revision(), 1);
    assert_eq!(accepted.state.active().len(), 1);
    let same = app.prepare_skill_use_for_test(request).await?;
    assert_eq!(same.outcome, SkillUseOutcome::AlreadyAttached);
    assert_eq!(same.expected_revision, 1);
    assert!(same.proposal_id.is_none());
    let repeated = app
        .confirm_skill_use_for_test(daily_confirm(&review))
        .await?;
    assert_eq!(repeated.outcome, SkillUseOutcome::AlreadyAttached);
    assert_eq!(repeated.state.revision(), 1);
    assert!(repeated.state.pending().is_empty());
    Ok(())
}

#[tokio::test]
async fn daily_use_binding_errors_do_not_modify_either_session() -> Result<()> {
    use zen_agent_app::{GetSessionSkillStateRequest, RuntimeBuilder, SkillUsageErrorKind};
    let app = RuntimeBuilder::sqlite_defaults()
        .with_skill_daily_use_ui_enabled(true)
        .build()
        .await?;
    let first = app.session().start_session().await?;
    let second = app.session().start_session().await?;
    let review = app
        .prepare_skill_use_for_test(daily_prepare(&first.session_id, "skill.safe-execution"))
        .await?;
    let mut wrong_name = daily_confirm(&review);
    wrong_name.skill_name = "skill.other".into();
    assert_eq!(
        app.confirm_skill_use_for_test(wrong_name)
            .await
            .unwrap_err()
            .kind(),
        SkillUsageErrorKind::NotFound
    );
    let mut wrong_session = daily_confirm(&review);
    wrong_session.session_id = second.session_id.clone();
    assert_eq!(
        app.confirm_skill_use_for_test(wrong_session)
            .await
            .unwrap_err()
            .kind(),
        SkillUsageErrorKind::NotFound
    );
    for session_id in [first.session_id, second.session_id] {
        let state = app
            .get_session_skill_state_for_test(GetSessionSkillStateRequest { session_id })
            .await?;
        assert_eq!(state.revision(), 0);
        assert!(state.active().is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn daily_use_parallel_prepares_reuse_one_transactional_proposal() -> Result<()> {
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_skill_daily_use_ui_enabled(true)
        .build()
        .await?;
    let session = app.session().start_session().await?;
    let request = daily_prepare(&session.session_id, "skill.safe-execution");
    let (left, right) = tokio::join!(
        app.prepare_skill_use_for_test(request.clone()),
        app.prepare_skill_use_for_test(request)
    );
    let (left, right) = (left?, right?);
    assert_eq!(left.proposal_id, right.proposal_id);
    assert!(left.proposal_id.is_some());
    let state = app
        .get_session_skill_state_for_test(zen_agent_app::GetSessionSkillStateRequest {
            session_id: session.session_id,
        })
        .await?;
    assert_eq!(state.pending().len(), 1);
    assert_eq!(state.revision(), 0);
    Ok(())
}

#[tokio::test]
async fn daily_use_flag_and_existing_capabilities_fail_without_writes() -> Result<()> {
    use zen_agent_app::{GetSessionSkillStateRequest, RuntimeBuilder, SkillUseOutcome};
    for builder in [
        RuntimeBuilder::sqlite_defaults(),
        RuntimeBuilder::sqlite_defaults()
            .with_skill_daily_use_ui_enabled(true)
            .with_skill_proposal_creation_enabled(false),
        RuntimeBuilder::sqlite_defaults()
            .with_skill_daily_use_ui_enabled(true)
            .with_session_skill_prompt_inheritance_enabled(false),
    ] {
        let app = builder.build().await?;
        let session = app.session().start_session().await?;
        let review = app
            .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.safe-execution"))
            .await?;
        assert!(matches!(
            review.outcome,
            SkillUseOutcome::FeatureDisabled | SkillUseOutcome::SetupRequired
        ));
        assert!(review.proposal_id.is_none());
        let mutation = app
            .confirm_skill_use_for_test(zen_agent_app::ConfirmSkillUseRequest {
                session_id: session.session_id.clone(),
                skill_name: "skill.safe-execution".into(),
                proposal_id: Uuid::new_v4().to_string(),
                expected_revision: 0,
                operator_source: zen_agent_app::SessionSkillOperatorSource::Api,
            })
            .await?;
        assert!(matches!(
            mutation.outcome,
            SkillUseOutcome::FeatureDisabled | SkillUseOutcome::SetupRequired
        ));
        let state = app
            .get_session_skill_state_for_test(GetSessionSkillStateRequest {
                session_id: session.session_id,
            })
            .await?;
        assert_eq!(state.revision(), 0);
        assert!(state.active().is_empty() && state.pending().is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn daily_use_revision_conflict_does_not_implicitly_retry() -> Result<()> {
    use zen_agent_app::{
        AttachSessionSkillDirectRequest, RuntimeBuilder, SessionSkillOperatorSource,
        SkillUseOutcome,
    };
    let app = RuntimeBuilder::sqlite_defaults()
        .with_skill_daily_use_ui_enabled(true)
        .build()
        .await?;
    let session = app.session().start_session().await?;
    let review = app
        .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.safe-execution"))
        .await?;
    app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
        session_id: session.session_id.clone(),
        skill_name: "skill.safe-execution".into(),
        expected_revision: 0,
        operator_source: SessionSkillOperatorSource::Api,
    })
    .await?;
    let mutation = app
        .confirm_skill_use_for_test(daily_confirm(&review))
        .await?;
    assert_eq!(mutation.outcome, SkillUseOutcome::Conflict);
    assert_eq!(mutation.state.revision(), 1);
    Ok(())
}

#[tokio::test]
async fn daily_use_expiry_requires_new_review_and_confirmed_state_survives_reconnect() -> Result<()>
{
    use zen_agent_app::{GetSessionSkillStateRequest, RuntimeBuilder, SkillUseOutcome};
    let temp = tempfile::tempdir()?;
    let db_url = format!(
        "sqlite://{}",
        temp.path()
            .join("daily.sqlite3")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let app = RuntimeBuilder::sqlite_defaults()
        .with_sqlite_runtime_state_store(store.clone())
        .with_skill_daily_use_ui_enabled(true)
        .build()
        .await?;
    let session = app.session().start_session().await?;
    let review = app
        .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.safe-execution"))
        .await?;
    let expires = review.expires_at_unix_secs.expect("expiry");
    assert!((295..=300).contains(&(expires - OffsetDateTime::now_utc().unix_timestamp())));
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        "UPDATE skill_attachment_proposals SET expires_at=?1, created_at=?3 WHERE proposal_id=?2",
    )
    .bind(
        (OffsetDateTime::now_utc() - time::Duration::seconds(1))
            .format(&time::format_description::well_known::Rfc3339)?,
    )
    .bind(review.proposal_id.as_ref())
    .bind(
        (OffsetDateTime::now_utc() - time::Duration::seconds(301))
            .format(&time::format_description::well_known::Rfc3339)?,
    )
    .execute(&pool)
    .await?;
    let expired = app
        .confirm_skill_use_for_test(daily_confirm(&review))
        .await?;
    assert_eq!(expired.outcome, SkillUseOutcome::Expired);
    assert_eq!(expired.state.revision(), 0);
    assert!(expired.state.active().is_empty());
    let fresh = app
        .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.safe-execution"))
        .await?;
    assert_eq!(fresh.outcome, SkillUseOutcome::ConfirmationRequired);
    assert_ne!(fresh.proposal_id, review.proposal_id);
    assert_eq!(
        app.confirm_skill_use_for_test(daily_confirm(&fresh))
            .await?
            .outcome,
        SkillUseOutcome::Attached
    );
    drop(app);
    let restored = RuntimeBuilder::sqlite_defaults()
        .with_sqlite_runtime_state_store(store)
        .with_skill_daily_use_ui_enabled(true)
        .build()
        .await?;
    let state = restored
        .get_session_skill_state_for_test(GetSessionSkillStateRequest {
            session_id: session.session_id.clone(),
        })
        .await?;
    assert_eq!(state.revision(), 1);
    assert_eq!(state.active().len(), 1);
    assert_eq!(
        restored
            .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.safe-execution"))
            .await?
            .outcome,
        SkillUseOutcome::AlreadyAttached
    );
    Ok(())
}

#[tokio::test]
async fn daily_use_keeps_pending_five_and_active_eight_without_fallback_or_eviction() -> Result<()>
{
    use zen_agent_app::{GetSessionSkillStateRequest, RuntimeBuilder, SkillUseOutcome};
    let temp = tempfile::tempdir()?;
    for index in 0..9 {
        let package = temp.path().join("skills").join(format!("capacity-{index}"));
        std::fs::create_dir_all(&package)?;
        std::fs::write(package.join("SKILL.md"), format!("---\nname: skill.capacity-{index}\ndescription: capacity fixture\nversion: 1.0.0\ncategory: test\n---\nCapacity instructions.\n"))?;
    }
    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(
        temp.path().join("profile"),
        temp.path().join("skills"),
    );
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!(
            "sqlite://{}",
            temp.path()
                .join("capacity.sqlite3")
                .to_string_lossy()
                .replace('\\', "/")
        ))
        .with_workspace_root(temp.path().to_path_buf())
        .with_skill_daily_use_ui_enabled(true)
        .build_with_chat_model_and_extension_catalog(zen_agent_adapters::StubChatModel, catalog)
        .await?;
    let session = app.session().start_session().await?;
    let mut reviews = Vec::new();
    for index in 0..5 {
        reviews.push(
            app.prepare_skill_use_for_test(daily_prepare(
                &session.session_id,
                &format!("skill.capacity-{index}"),
            ))
            .await?,
        );
    }
    let blocked = app
        .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.capacity-5"))
        .await?;
    assert_eq!(blocked.outcome, SkillUseOutcome::Blocked);
    assert!(blocked.proposal_id.is_none());
    let state = app
        .get_session_skill_state_for_test(GetSessionSkillStateRequest {
            session_id: session.session_id.clone(),
        })
        .await?;
    assert_eq!(state.pending().len(), 5);
    assert!(state.active().is_empty());
    for (revision, review) in reviews.iter().enumerate() {
        let mut request = daily_confirm(review);
        request.expected_revision = revision as u64;
        assert_eq!(
            app.confirm_skill_use_for_test(request).await?.outcome,
            SkillUseOutcome::Attached
        );
    }
    for index in 5..8 {
        let review = app
            .prepare_skill_use_for_test(daily_prepare(
                &session.session_id,
                &format!("skill.capacity-{index}"),
            ))
            .await?;
        assert_eq!(
            app.confirm_skill_use_for_test(daily_confirm(&review))
                .await?
                .outcome,
            SkillUseOutcome::Attached
        );
    }
    let ninth = app
        .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.capacity-8"))
        .await?;
    let blocked = app
        .confirm_skill_use_for_test(daily_confirm(&ninth))
        .await?;
    assert_eq!(blocked.outcome, SkillUseOutcome::Blocked);
    assert_eq!(blocked.state.revision(), 8);
    assert_eq!(blocked.state.active().len(), 8);
    assert_eq!(blocked.state.pending().len(), 1);
    Ok(())
}

#[tokio::test]
async fn usage_latest_root_binding_does_not_choose_a_more_recent_child() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            workspace_id: "workspace-1".into(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let mut roots = Vec::new();
    for (index, turn) in ["A", "B", "child-B"].iter().enumerate() {
        roots.push(
            store
                .create_task(TaskRecord {
                    task_id: TaskId(Uuid::new_v4()),
                    session_id: session_id.clone(),
                    turn_id: (*turn).into(),
                    workspace_id: "workspace-1".into(),
                    input_text: "private".into(),
                    lifecycle_state: TaskLifecycleState::Completed,
                    created_at: now + time::Duration::seconds(index as i64),
                    updated_at: now,
                })
                .await?,
        );
    }
    for (kind, payload) in [
        (
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"turn_id":"A","prompt_text":"private A"}),
        ),
        (
            RuntimeEventKind::SkillContextAttached,
            serde_json::json!({"task_id":roots[0].task_id.0.to_string(),"skill_name":"skill.old"}),
        ),
        (
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"turn_id":"B","prompt_text":"private B"}),
        ),
        (
            RuntimeEventKind::SkillContextAttached,
            serde_json::json!({"task_id":roots[2].task_id.0.to_string(),"skill_name":"skill.child"}),
        ),
    ] {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: 0,
                event_kind: kind,
                payload_json: payload.to_string(),
                recorded_at: now,
            })
            .await?;
    }
    let latest = store
        .get_latest_submitted_skill_turn(&session_id)
        .await?
        .expect("latest submitted");
    let root = store
        .get_task_for_turn(&session_id, &latest.turn_id)
        .await?
        .expect("exact root");
    assert_eq!(root.task_id, roots[1].task_id);
    assert_eq!(
        store
            .get_latest_task_for_session(&session_id)
            .await?
            .expect("latest task")
            .task_id,
        roots[2].task_id
    );
    let evidence = store
        .read_skill_turn_evidence(&SkillTurnEvidenceQuery {
            session_id,
            after_sequence_no: latest.prompt_sequence_no,
            through_sequence_no: latest.through_sequence_no,
            limit: 4096,
        })
        .await?;
    assert!(!evidence.payload_unavailable && !evidence.has_more);
    assert!(evidence
        .events
        .iter()
        .all(|event| !event.payload_json.contains("skill.old")));
    assert!(evidence
        .events
        .iter()
        .all(
            |event| serde_json::from_str::<serde_json::Value>(&event.payload_json).unwrap()
                ["task_id"]
                != root.task_id.0.to_string()
        ));
    Ok(())
}

#[tokio::test]
async fn daily_use_old_accepted_proposal_does_not_claim_attached_after_removal() -> Result<()> {
    use zen_agent_app::{
        DetachSessionSkillRequest, RuntimeBuilder, SessionSkillOperatorSource, SkillUseOutcome,
    };
    let app = RuntimeBuilder::sqlite_defaults()
        .with_skill_daily_use_ui_enabled(true)
        .build()
        .await?;
    let session = app.session().start_session().await?;
    let review = app
        .prepare_skill_use_for_test(daily_prepare(&session.session_id, "skill.safe-execution"))
        .await?;
    app.confirm_skill_use_for_test(daily_confirm(&review))
        .await?;
    app.detach_session_skill_for_test(DetachSessionSkillRequest {
        session_id: session.session_id,
        skill_name: "skill.safe-execution".into(),
        expected_revision: 1,
        operator_source: SessionSkillOperatorSource::Api,
    })
    .await?;
    let repeated = app
        .confirm_skill_use_for_test(daily_confirm(&review))
        .await?;
    assert_eq!(repeated.outcome, SkillUseOutcome::Conflict);
    assert!(repeated.state.active().is_empty());
    assert_eq!(repeated.state.revision(), 2);
    Ok(())
}
