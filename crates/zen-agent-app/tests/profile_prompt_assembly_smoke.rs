use anyhow::Result;
use zen_agent_app::{
    assemble_turn_messages_with_compression_context_for_test, CompressionPromptContext,
    CreateFollowUpRequest, CreateStewardshipGoalRequest,
};

#[test]
fn prompt_assembly_renders_bounded_checkpoint_context_and_recovery_note() -> Result<()> {
    let checkpoint_block = "MICROCOMPACT CHECKPOINT\n- layer=microcompact\n- source_range=2..8\n- retained=2 dropped=5";
    let (messages, trace) = assemble_turn_messages_with_compression_context_for_test(
        "default",
        CompressionPromptContext {
            compressed_context: Some("COMPRESSED CONTEXT"),
            checkpoint_block: Some(checkpoint_block),
            checkpoint_layer: Some("microcompact"),
            checkpoint_source_range: Some((2, 8)),
        },
        "continue",
        true,
        Some(8),
        Some(2),
        Some(8),
        Some("threshold_exceeded"),
        "projection=persisted checkpoint=microcompact source_range=2..8".to_owned(),
    )?;

    assert!(messages[0]
        .content
        .contains("COMPRESSION CHECKPOINT CONTEXT"));
    assert!(messages[0].content.contains("MICROCOMPACT CHECKPOINT"));
    assert!(trace.recovery_note.contains("checkpoint=microcompact"));
    Ok(())
}

#[tokio::test]
async fn active_profile_facts_are_injected_into_system_context() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "concise implementation plan".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "another concise implementation plan".to_owned(),
        )
        .await?;

    let fact = service
        .learning()
        .list_profile_facts(Some("ACTIVE".to_owned()), 16)
        .await?
        .into_iter()
        .find(|fact| fact.profile_key == "preference.output.concise_plans")
        .expect("active fact");
    assert_eq!(fact.value, "Prefer concise implementation plans.");

    service
        .submit_prompt_and_capture_messages(
            started.session_id.clone(),
            "use my preferences".to_owned(),
        )
        .await?;

    let system = captured_system_for_prompt(&service, "use my preferences");
    assert!(
        system.contains("ACTIVE PROFILE FACTS"),
        "system prompt missing active profile facts:\n{system}"
    );
    assert!(system.contains("Prefer concise implementation plans."));
    assert!(system.contains("SELF-IMPROVEMENT POLICY"));
    Ok(())
}

#[tokio::test]
async fn disabled_profile_facts_are_not_injected() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "concise implementation plan".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "another concise implementation plan".to_owned(),
        )
        .await?;

    let fact = service
        .learning()
        .list_profile_facts(Some("ACTIVE".to_owned()), 16)
        .await?
        .into_iter()
        .find(|fact| fact.profile_key == "preference.output.concise_plans")
        .expect("active fact");
    service
        .learning()
        .disable_profile_fact(fact.profile_fact_id, "operator disabled".to_owned())
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "use my preferences".to_owned())
        .await?;
    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(!system.contains("ACTIVE PROFILE FACTS"));
    Ok(())
}

#[tokio::test]
async fn prompt_assembly_renders_self_improvement_policy() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id,
            "finish this task and remember useful project constraints".to_owned(),
        )
        .await?;

    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(system.contains("SELF-IMPROVEMENT POLICY"));
    assert!(system.contains("You may propose learning intents"));
    assert!(system
        .contains("Do not write profile facts, skills, schedules, files, or databases directly"));
    assert!(system.contains("Allowed intent kinds: MEMORY_NOTE, PROFILE_FACT_UPDATE, SKILL_CANDIDATE, GOAL_LEARNING_SUMMARY, SCHEDULE_LEARNING_FEEDBACK, MEMORY_EVIDENCE_CHUNK"));
    assert!(system.contains("bypass operator review"));
    Ok(())
}

#[tokio::test]
async fn prompt_assembly_injects_bounded_memory_evidence_summary() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .ingest_memory_evidence_for_test(
            started.session_id.clone(),
            None,
            format!(
                "stable project constraint\n{}",
                "full raw transcript blob ".repeat(40)
            ),
        )
        .await?;
    service
        .submit_prompt_and_capture_messages(started.session_id, "use evidence".to_owned())
        .await?;

    let system = captured_system_for_prompt(&service, "use evidence");
    assert!(system.contains("MEMORY EVIDENCE SUMMARY"));
    assert!(system.contains("source=SESSION"));
    assert!(system.contains("stable project constraint"));
    assert!(!system.contains(&"full raw transcript blob ".repeat(20)));
    Ok(())
}

#[tokio::test]
async fn dropped_buffered_and_sealed_evidence_are_not_injected_until_policy_allows() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .memory()
        .ingest_memory_evidence_for_test(started.session_id.clone(), None, "   \n".to_owned())
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "hello".to_owned())
        .await?;
    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(!system.contains("MEMORY EVIDENCE SUMMARY"));
    Ok(())
}

#[tokio::test]
async fn readiness_includes_ecosystem_local_without_runtime_side_effects() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    let ecosystem = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "ecosystem.local")
        .expect("ecosystem readiness check");

    assert!(ecosystem.message.contains("side_effects=none"));
    Ok(())
}

#[tokio::test]
async fn goal_view_retrieval_prefers_goal_scoped_evidence_over_workspace_fallback() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Evidence order".to_owned(),
            success_criteria: "Goal evidence is first.".to_owned(),
            stewardship_scope: "memory evidence".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: started.session_id.clone(),
            action_summary: "Keep goal active".to_owned(),
        })
        .await?;
    service
        .memory()
        .ingest_memory_evidence_for_test(
            started.session_id.clone(),
            None,
            "workspace fallback fact".to_owned(),
        )
        .await?;
    service
        .memory()
        .ingest_memory_evidence_for_test(
            started.session_id.clone(),
            Some(goal.goal_id),
            "goal scoped fact".to_owned(),
        )
        .await?;

    service
        .submit_prompt_and_capture_messages(started.session_id, "use goal memory".to_owned())
        .await?;
    let system = captured_system_for_prompt(&service, "use goal memory");
    let goal_position = system.find("source=GOAL").expect("goal evidence");
    let session_position = system.find("source=SESSION").expect("session evidence");
    assert!(goal_position < session_position);
    assert!(system.contains("goal scoped fact"));
    assert!(system.contains("workspace fallback fact"));
    Ok(())
}

#[tokio::test]
async fn session_view_retrieval_does_not_leak_unrelated_workspace_evidence_when_goal_absent(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let first = service.session().start_session().await?;
    let second = service.session().start_session().await?;
    service
        .memory()
        .ingest_memory_evidence_for_test(
            first.session_id.clone(),
            None,
            "first session fact".to_owned(),
        )
        .await?;
    service
        .memory()
        .ingest_memory_evidence_for_test(
            second.session_id.clone(),
            None,
            "unrelated session fact".to_owned(),
        )
        .await?;

    service
        .submit_prompt_and_capture_messages(first.session_id, "use session evidence".to_owned())
        .await?;
    let system = captured_system_for_prompt(&service, "use session evidence");
    assert!(system.contains("MEMORY EVIDENCE SUMMARY"));
    assert!(system.contains("source=SESSION"));
    assert!(system.contains("first session fact"));
    assert!(!system.contains("unrelated session fact"));
    Ok(())
}

#[tokio::test]
async fn visible_tool_resolution_does_not_remove_profile_context() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "hello".to_owned())
        .await?;

    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(system.contains("SELF-IMPROVEMENT POLICY"));
    let visible = service.list_visible_tools_for_model().await?;
    let requests = service.captured_requests_for_test();
    let sent = &requests.last().expect("model request").tools;
    // Planning can reorder schemas. Compare the complete catalog for this short prompt.
    let mut expected_names: Vec<_> = visible.iter().map(|tool| tool.name.as_str()).collect();
    let mut sent_names: Vec<_> = sent.iter().map(|tool| tool.name.as_str()).collect();
    expected_names.sort_unstable();
    sent_names.sort_unstable();
    assert_eq!(sent_names, expected_names);
    assert!(sent_names.contains(&"native.fs.grep"));
    Ok(())
}

#[tokio::test]
async fn cross_user_profile_facts_and_legacy_rows_never_leak_into_other_members_prompt(
) -> Result<()> {
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_adapters::SqliteRuntimeStateStore;
    use zen_agent_domain::{
        ExperienceRecordId, ProfileFact, ProfileFactId, ProfileFactKind, ProfileFactScope,
        ProfileFactState, SessionId, SessionLifecycleState, SessionRecord, UserId,
    };
    use zen_agent_ports::{ProfileFactStorePort, SessionStorePort, TeamIdentityStorePort};

    let temp = tempfile::tempdir()?;
    let db_url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("cross-user-profile.sqlite3").display()
    );
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_memory_aware()
        .await?;

    let member_a = UserId(Uuid::new_v4());
    let member_b = UserId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    for (owner, value) in [
        (UserId::local_single_user(), "LEGACY_LOCAL_FACT_DO_NOT_LEAK"),
        (member_a, "SECRET_PREF_USER_A_DO_NOT_LEAK"),
        (member_b, "OWN_PREF_USER_B_EXPECTED"),
    ] {
        store
            .upsert_profile_fact(ProfileFact {
                profile_fact_id: ProfileFactId(Uuid::new_v4()),
                owner_id: owner,
                profile_key: "preference.output.concise_plans".to_owned(),
                workspace_id: None,
                kind: ProfileFactKind::Preference,
                scope: ProfileFactScope::User,
                state: ProfileFactState::Active,
                value: value.to_owned(),
                explanation: "seed".to_owned(),
                confidence: 90,
                stable_evidence_count: 2,
                source_experience_ids: vec![ExperienceRecordId(Uuid::new_v4())],
                disabled_reason: None,
                reset_at: None,
                created_at: now,
                updated_at: now,
            })
            .await?;
    }

    let session_b = SessionId(Uuid::new_v4());
    store
        .create_session(SessionRecord {
            owner_id: member_b,
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_b.clone(),
            workspace_id: "default".to_owned(),
            authorization_root: temp.path().to_path_buf(),
            working_directory: temp.path().to_path_buf(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let member_b_user = zen_agent_domain::TeamUser {
        user_id: member_b,
        display_name: "Member B".to_owned(),
        org_role: zen_agent_domain::OrgRole::Member,
        enabled: true,
    };
    store.create_user(&member_b_user).await?;
    let ingress = zen_agent_app::TrustedIngressContext::remote_http().with_actor(
        zen_agent_domain::ActorContext::from_verified(
            &member_b_user,
            zen_agent_domain::ExecutionOrigin::RemoteHttp,
        ),
    )?;
    service
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: session_b.0.to_string(),
                prompt_text: "check member b profile isolation".to_owned(),
                turn_id: None,
                skill_names: Vec::new(),
            },
            ingress,
        )
        .await?;

    let system = captured_system_for_prompt(&service, "check member b profile isolation");
    assert!(
        system.contains("OWN_PREF_USER_B_EXPECTED"),
        "member B must see own active profile fact:\n{system}"
    );
    assert!(
        !system.contains("SECRET_PREF_USER_A_DO_NOT_LEAK"),
        "member A profile fact leaked into member B prompt:\n{system}"
    );
    assert!(
        !system.contains("LEGACY_LOCAL_FACT_DO_NOT_LEAK"),
        "legacy local_single_user profile fact leaked into member B prompt:\n{system}"
    );
    Ok(())
}

fn captured_system_for_prompt(
    service: &zen_agent_app::MemoryAwareZenAgentApp,
    prompt: &str,
) -> String {
    service
        .captured_requests_for_test()
        .into_iter()
        .find(|request| {
            !request.tools.is_empty()
                && request
                    .tools
                    .iter()
                    .any(|tool| tool.name == "native.fs.grep")
                && request
                    .messages
                    .iter()
                    .any(|message| message.content == prompt)
        })
        .map(|request| zen_agent_app::combined_system_message_content(&request.messages))
        .unwrap_or_else(|| panic!("missing captured model request for prompt `{prompt}`"))
}
