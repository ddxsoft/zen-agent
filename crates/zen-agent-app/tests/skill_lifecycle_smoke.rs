use anyhow::Result;

#[tokio::test]
async fn approved_remote_registry_staged_proposal_review_creates_staged_proposal_only() -> Result<()>
{
    let db_url = temp_db_url("remote-registry-staged-proposal-approved");
    let registry_index = write_remote_registry_fixture_index()?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_remote_registry(registry_index.to_string_lossy().to_string())
        .await?;
    service
        .extensions()
        .refresh_remote_registry("registry.docs".to_owned())
        .await?;
    let before_tools = service.list_visible_tools_for_model().await?.len();

    let review = service
        .extensions()
        .open_remote_registry_install_review(
            "registry.docs".to_owned(),
            "skill.docs-search".to_owned(),
        )
        .await?;
    let approved = service
        .extensions()
        .approve_remote_registry_install_review(
            review.review_id.clone(),
            "operator:test".to_owned(),
            "stage for later import".to_owned(),
        )
        .await?;
    let proposals = service
        .extensions()
        .list_remote_registry_staged_proposals()
        .await?;

    assert_eq!(approved.decision, "approved_for_staging");
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].review_id, review.review_id);
    assert_eq!(proposals[0].state, "staged");
    assert_eq!(
        service.list_visible_tools_for_model().await?.len(),
        before_tools
    );
    assert!(service
        .extensions()
        .inspect_skill_package("skill.docs-search".to_owned())
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn rejected_remote_registry_staged_proposal_review_creates_no_staged_proposal() -> Result<()>
{
    let db_url = temp_db_url("remote-registry-staged-proposal-rejected");
    let registry_index = write_remote_registry_fixture_index()?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_remote_registry(registry_index.to_string_lossy().to_string())
        .await?;
    service
        .extensions()
        .refresh_remote_registry("registry.docs".to_owned())
        .await?;
    let review = service
        .extensions()
        .open_remote_registry_install_review(
            "registry.docs".to_owned(),
            "skill.docs-search".to_owned(),
        )
        .await?;

    let rejected = service
        .extensions()
        .reject_remote_registry_install_review(
            review.review_id,
            "operator:test".to_owned(),
            "not approved".to_owned(),
        )
        .await?;

    assert_eq!(rejected.decision, "rejected");
    assert!(service
        .extensions()
        .list_remote_registry_staged_proposals()
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn accepted_skill_candidate_imports_into_inactive_lifecycle_entry_and_can_activate(
) -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = app.session().start_session().await?;

    app.session()
        .submit_prompt(
            session.session_id.clone(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    app.session()
        .submit_prompt(
            session.session_id.clone(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;

    let mut candidates = app
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let accepted = app
        .learning()
        .accept_skill_candidate(
            candidates.remove(0).skill_candidate_id,
            "accepted for lifecycle import".to_owned(),
        )
        .await?
        .expect("accepted candidate");

    let imported = app
        .learning()
        .import_skill_candidate(
            accepted.skill_candidate_id.clone(),
            "import accepted candidate".to_owned(),
        )
        .await?
        .expect("imported entry");

    assert_eq!(imported.state, "ACTIVE");
    assert!(imported.active_version_id.is_none());
    assert_eq!(imported.versions.len(), 1);
    assert_eq!(imported.versions[0].rollout_state, "INACTIVE");
    assert_eq!(
        imported.versions[0].source_candidate_id.as_deref(),
        Some(accepted.skill_candidate_id.as_str())
    );

    let activated = app
        .learning()
        .activate_skill_version(
            imported.skill_registry_entry_id.clone(),
            imported.versions[0].skill_version_id.clone(),
        )
        .await?
        .expect("activated entry");
    assert_eq!(
        activated.active_version_id.as_deref(),
        Some(activated.versions[0].skill_version_id.as_str())
    );
    assert_eq!(activated.versions[0].rollout_state, "ACTIVE");

    let disabled = app
        .learning()
        .disable_skill_registry_entry(imported.skill_registry_entry_id.clone())
        .await?
        .expect("disabled entry");
    assert_eq!(disabled.state, "DISABLED");

    let retired = app
        .learning()
        .retire_skill_registry_entry(imported.skill_registry_entry_id)
        .await?
        .expect("retired entry");
    assert_eq!(retired.state, "RETIRED");
    Ok(())
}

#[tokio::test]
async fn non_accepted_skill_candidate_cannot_be_imported_into_lifecycle_registry() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = app.session().start_session().await?;

    app.session()
        .submit_prompt(
            session.session_id,
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    let candidate = app
        .learning()
        .list_skill_candidates(None, 20)
        .await?
        .into_iter()
        .find(|candidate| candidate.state == "PROPOSED")
        .expect("proposed candidate");

    let err = app
        .learning()
        .import_skill_candidate(
            candidate.skill_candidate_id,
            "should be rejected".to_owned(),
        )
        .await
        .expect_err("non-accepted candidate import should fail");
    assert!(err.to_string().contains("ACCEPTED"));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_auto_attaches_active_lifecycle_skill_context_and_emits_version_evidence(
) -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = app.session().start_session().await?;
    let imported = seed_and_activate_lifecycle_skill(&app, &session.session_id).await?;

    app.submit_prompt_and_capture_messages(
        session.session_id.clone(),
        "hello lifecycle".to_owned(),
    )
    .await?;
    let captured = app.captured_messages_for_test();
    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(system.contains("Loaded skill blocks:"));
    assert!(system.contains("Planning workflow"));
    assert!(system
        .contains("Prefer concise implementation plans and include focused validation commands."));

    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    let attached = events
        .iter()
        .rev()
        .find(|event| event.event_kind == "SkillContextAttached")
        .expect("skill attachment event");
    assert!(attached.payload_json.contains("\"source\":\"lifecycle\""));
    assert!(attached
        .payload_json
        .contains(&imported.versions[0].skill_version_id));
    Ok(())
}

#[tokio::test]
async fn terminal_task_updates_active_skill_effectiveness_metrics() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = app.session().start_session().await?;
    let imported = seed_and_activate_lifecycle_skill(&app, &session.session_id).await?;

    app.session()
        .submit_prompt(session.session_id.clone(), "hello metrics".to_owned())
        .await?;
    let entries = app
        .learning()
        .list_skill_registry_entries(Some("ACTIVE".to_owned()), 20)
        .await?;
    let entry = entries
        .into_iter()
        .find(|entry| entry.skill_registry_entry_id == imported.skill_registry_entry_id)
        .expect("entry");
    let version = entry
        .versions
        .iter()
        .find(|version| version.rollout_state == "ACTIVE")
        .expect("active version");
    assert!(version.usage_count >= 1);
    assert!(version.successful_usage_count >= 1);
    assert_eq!(version.latest_outcome.as_deref(), Some("COMPLETED"));
    Ok(())
}

#[tokio::test]
async fn skill_lifecycle_readiness_reports_active_versions_and_rollback_posture() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = app.session().start_session().await?;
    let imported = seed_and_activate_lifecycle_skill(&app, &session.session_id).await?;

    let readiness = app.learning().inspect_skill_lifecycle_readiness().await?;

    assert!(readiness.active_entry_count >= 1);
    assert!(readiness.active_version_count >= 1);
    assert!(readiness.content_hash_present_count >= 1);
    assert!(readiness
        .entries
        .iter()
        .any(
            |entry| entry.skill_registry_entry_id == imported.skill_registry_entry_id
                && entry.active_version_id.is_some()
                && entry.reason_code == "skill.lifecycle.ready"
        ));
    assert!(!readiness.evidence_json.contains("SECRET_VALUE"));
    Ok(())
}

#[tokio::test]
async fn skill_lifecycle_readiness_reports_rollback_capable_entries() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = app.session().start_session().await?;
    app.session()
        .submit_prompt(
            session.session_id.clone(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    app.session()
        .submit_prompt(
            session.session_id.clone(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;
    let mut candidates = app
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let accepted = app
        .learning()
        .accept_skill_candidate(
            candidates.remove(0).skill_candidate_id,
            "accepted for rollback test".to_owned(),
        )
        .await?
        .expect("accepted");
    let imported_v1 = app
        .learning()
        .import_skill_candidate(
            accepted.skill_candidate_id.clone(),
            "import first version".to_owned(),
        )
        .await?
        .expect("imported v1");
    let activated_v1 = app
        .learning()
        .activate_skill_version(
            imported_v1.skill_registry_entry_id.clone(),
            imported_v1.versions[0].skill_version_id.clone(),
        )
        .await?
        .expect("activated v1");
    let imported_v2 = app
        .learning()
        .import_skill_candidate(
            accepted.skill_candidate_id,
            "import second version".to_owned(),
        )
        .await?
        .expect("imported v2");
    let v2 = imported_v2
        .versions
        .iter()
        .find(|version| version.skill_version_id != activated_v1.versions[0].skill_version_id)
        .expect("second version")
        .skill_version_id
        .clone();
    let activated_v2 = app
        .learning()
        .activate_skill_version(imported_v2.skill_registry_entry_id.clone(), v2)
        .await?
        .expect("activated v2");

    let rolled_back = app
        .learning()
        .rollback_skill_registry_entry(
            activated_v2.skill_registry_entry_id.clone(),
            activated_v1.versions[0].skill_version_id.clone(),
        )
        .await?
        .expect("rolled back");
    let readiness = app.learning().inspect_skill_lifecycle_readiness().await?;

    assert!(readiness.rollback_capable_entry_count >= 1);
    assert!(readiness
        .entries
        .iter()
        .any(
            |entry| entry.skill_registry_entry_id == rolled_back.skill_registry_entry_id
                && entry.reason_code == "skill.lifecycle.rollback_available"
        ));
    Ok(())
}

#[tokio::test]
async fn skill_lifecycle_readiness_does_not_mutate_registry_state() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = app.session().start_session().await?;
    app.session()
        .submit_prompt(
            session.session_id.clone(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    app.session()
        .submit_prompt(
            session.session_id,
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;
    let mut candidates = app
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let accepted = app
        .learning()
        .accept_skill_candidate(
            candidates.remove(0).skill_candidate_id,
            "accepted for read-only readiness test".to_owned(),
        )
        .await?
        .expect("accepted");
    app.learning()
        .import_skill_candidate(accepted.skill_candidate_id, "import inactive".to_owned())
        .await?
        .expect("imported inactive");

    let before = app.learning().list_skill_registry_entries(None, 20).await?;
    let _readiness = app.learning().inspect_skill_lifecycle_readiness().await?;
    let after = app.learning().list_skill_registry_entries(None, 20).await?;

    assert_eq!(before, after);
    Ok(())
}

async fn seed_and_activate_lifecycle_skill(
    app: &zen_agent_app::MemoryAwareRecordingApp,
    session_id: &str,
) -> Result<zen_agent_app::SkillRegistryEntrySnapshot> {
    app.session()
        .submit_prompt(
            session_id.to_owned(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    app.session()
        .submit_prompt(
            session_id.to_owned(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;

    let mut candidates = app
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let accepted = app
        .learning()
        .accept_skill_candidate(
            candidates.remove(0).skill_candidate_id,
            "accepted for lifecycle import".to_owned(),
        )
        .await?
        .expect("accepted");
    let imported = app
        .learning()
        .import_skill_candidate(
            accepted.skill_candidate_id,
            "import accepted candidate".to_owned(),
        )
        .await?
        .expect("imported");
    app.learning()
        .activate_skill_version(
            imported.skill_registry_entry_id.clone(),
            imported.versions[0].skill_version_id.clone(),
        )
        .await?
        .expect("activated");
    Ok(imported)
}

fn temp_db_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "zen-agent-skill-lifecycle-{name}-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn write_remote_registry_fixture_index() -> Result<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "zen-agent-remote-registry-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir)?;
    let index = dir.join("registry-index.json");
    std::fs::write(
        &index,
        r#"{"entries":[{"entry_id":"skill.docs-search","kind":"skill_package","name":"Docs Search","summary":"Search docs.","publisher":"docs-team","version":"1.0.0","digest_algorithm":"sha256","digest":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","license":"MIT","capability_declarations":["prompt_context"],"required_credentials":["credential.registry.docs"],"required_transports":["http"],"declared_sandbox_profile":"workspace_read","declared_approval_requirement":"operator_review","declared_budget_hint":"low"}]}"#,
    )?;
    Ok(index)
}
