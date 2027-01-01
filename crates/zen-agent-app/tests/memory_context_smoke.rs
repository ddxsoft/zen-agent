use anyhow::Result;
use uuid::Uuid;
use zen_agent_app::CreateStewardshipGoalRequest;
use zen_agent_app::MemoryOnDemandRecallInput;
use zen_agent_domain::{
    ContextBudgetPolicy, ContextSectionBudget, ContextSectionPriority, FrontierRuntimeMode,
    MemoryArchivistMode, MemoryArchivistTrigger, MemoryDepositionCandidate, MemoryDepositionKind,
    MemoryDepositionPolicy, MemoryDepositionSource, MemoryDepositionState, MemoryId,
    MemoryImportanceSignal, MemoryImportanceTag, MemoryScope,
};

fn on_demand_recall_input(query_text: &str) -> MemoryOnDemandRecallInput {
    MemoryOnDemandRecallInput {
        workspace_id: "default".to_owned(),
        session_id: None,
        query_text: query_text.to_owned(),
        scopes: vec!["USER".to_owned(), "WORKSPACE".to_owned()],
        limit: 1,
        min_score: Some(1),
        external_scope: None,
        char_budget: 64,
    }
}

#[tokio::test]
async fn prompt_sections_redact_raw_secret_like_values() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let raw_values = [
        "sk-live-m3-secret",
        "api_key=m3-secret-value",
        "token=m3-secret-value",
        "secret=m3-secret-value",
    ];
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "redaction".to_owned(),
            raw_values.join(" "),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "redaction".to_owned())
        .await?;
    let system = zen_agent_app::combined_system_message_content(&captured);
    for value in raw_values {
        assert!(!system.contains(value));
    }
    assert!(system.contains("[REDACTED]"));
    Ok(())
}

#[tokio::test]
async fn memory_deposition_policy_defaults_disabled_and_writes_no_candidates() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;

    let policy = service.memory().memory_deposition_policy_for_test();
    assert!(!policy.enabled);

    let skipped = service
        .memory()
        .propose_memory_deposition_candidate_for_test(make_memory_deposition_candidate_for_test(
            "default",
        ))
        .await?;
    assert_eq!(skipped.state.as_str(), "skipped");
    assert_eq!(
        skipped.skip_reason.expect("skip reason").as_str(),
        "policy_disabled"
    );

    let candidates = service
        .memory()
        .list_latest_memory_deposition_candidates_for_test("default", 10)
        .await?;
    assert!(candidates.is_empty());
    Ok(())
}

#[tokio::test]
async fn memory_deposition_policy_can_be_enabled_through_runtime_test_builder() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;

    assert!(service.memory().memory_deposition_policy_for_test().enabled);
    Ok(())
}

#[tokio::test]
async fn deterministic_archivist_explicit_run_proposes_bounded_candidates() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
        max_source_events: 8,
        max_candidates: 3,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: started.session_id.clone(),
                turn_id: None,
                prompt_text: "I prefer concise implementation plans".to_owned(),
                skill_names: vec![],
            },
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:50051".parse()?,
                Some("127.0.0.1:50052".parse()?),
            )?,
        )
        .await?;
    service
        .memory()
        .ingest_memory_evidence_for_test(
            started.session_id.clone(),
            None,
            "Decision: use SQLite deposition evidence tables before committed memory writes."
                .to_owned(),
        )
        .await?;

    let run = service
        .memory()
        .run_memory_archivist_for_test(started.workspace_id.clone(), Some(started.session_id))
        .await?;
    assert_eq!(run.trigger, "explicit");
    assert!(run.proposed_count + run.skipped_count + run.duplicate_count > 0);

    let candidates = service
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&started.workspace_id, 10)
        .await?;
    assert!(!candidates.is_empty());
    assert!(candidates.len() <= 3);
    assert!(candidates
        .iter()
        .all(|candidate| candidate.source_sequence_start.is_some()));
    assert!(candidates
        .iter()
        .all(|candidate| !candidate.content_preview.contains("sk-")));
    Ok(())
}

#[tokio::test]
async fn archivist_policy_disabled_records_no_run_or_candidate() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let run = service
        .memory()
        .run_memory_archivist_for_test(started.workspace_id.clone(), Some(started.session_id))
        .await?;
    assert_eq!(run.trigger, "explicit");
    assert_eq!(run.proposed_count, 0);
    assert_eq!(run.skipped_count, 1);

    let candidates = service
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&started.workspace_id, 10)
        .await?;
    let runs = service
        .memory()
        .list_latest_memory_deposition_runs_for_test(&started.workspace_id, 10)
        .await?;
    assert!(candidates.is_empty());
    assert!(runs.is_empty());
    Ok(())
}

#[tokio::test]
async fn archivist_reentry_guard_degrades_concurrent_run() -> Result<()> {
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
        .memory()
        .mark_memory_archivist_running_for_test(started.workspace_id.clone())
        .await?;
    let run = service
        .memory()
        .run_memory_archivist_for_test(started.workspace_id.clone(), Some(started.session_id))
        .await?;

    assert_eq!(run.proposed_count, 0);
    assert_eq!(run.degraded_count, 1);
    let runs = service
        .memory()
        .list_latest_memory_deposition_runs_for_test(&started.workspace_id, 10)
        .await?;
    assert_eq!(runs[0].degraded_count, 1);
    Ok(())
}

#[tokio::test]
async fn accepted_archivist_candidate_writes_sanitized_memory_truth() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
        auto_accept_kinds: vec![MemoryDepositionKind::Decision],
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .run_memory_archivist_with_source_for_test(
            started.workspace_id.clone(),
            "Decision: use deterministic archivist; secret=raw-secret sk-live-m2-secret".to_owned(),
        )
        .await?;

    let candidates = service
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&started.workspace_id, 10)
        .await?;
    let accepted = candidates
        .iter()
        .find(|candidate| candidate.state.as_str() == "accepted")
        .expect("accepted candidate");
    assert!(accepted.accepted_memory_id.is_some());
    assert!(!accepted.content_preview.contains("raw-secret"));
    assert!(!accepted.content_preview.contains("sk-live-m2-secret"));

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id,
            "deterministic archivist decision".to_owned(),
        )
        .await?;
    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(system.contains("[REDACTED]"));
    assert!(!system.contains("raw-secret"));
    assert!(!system.contains("sk-live-m2-secret"));
    Ok(())
}

#[tokio::test]
async fn enabled_deposition_proposes_user_preference_for_explicit_user_edict() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;

    let candidate = service
        .memory()
        .propose_memory_deposition_for_test(make_explicit_user_edict_for_test(
            "Always use concise implementation plans.",
        ))
        .await?;

    assert_eq!(candidate.state.as_str(), "proposed");
    assert_eq!(candidate.scope, MemoryScope::User);
    assert_eq!(candidate.kind.as_str(), "preference");
    assert_eq!(candidate.confidence_label, "high");
    assert!(!candidate.content_preview.contains("sk-"));
    Ok(())
}

#[tokio::test]
async fn enabled_deposition_proposes_workspace_decision_for_stable_decision() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;

    let candidate = service
        .memory()
        .propose_memory_deposition_for_test(make_stable_workspace_decision_for_test("default"))
        .await?;

    assert_eq!(candidate.state.as_str(), "proposed");
    assert_eq!(candidate.scope, MemoryScope::Workspace);
    assert_eq!(candidate.kind.as_str(), "decision");
    assert_eq!(candidate.confidence_label, "high");
    Ok(())
}

#[tokio::test]
async fn deposition_candidate_preserves_original_importance_signal() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;

    let explicit = service
        .memory()
        .propose_memory_deposition_for_test(make_explicit_user_edict_for_test(
            "Always use concise implementation plans.",
        ))
        .await?;
    assert_eq!(
        explicit.importance_signal,
        Some(MemoryImportanceSignal::ExplicitUserEdict)
    );

    let low = service
        .memory()
        .propose_memory_deposition_for_test(make_low_confidence_decision_for_test("default"))
        .await?;
    assert_eq!(
        low.importance_signal,
        Some(MemoryImportanceSignal::StableWorkspaceDecision)
    );
    assert_eq!(low.confidence_label, "low");
    assert_eq!(low.state.as_str(), "skipped");
    Ok(())
}

#[tokio::test]
async fn deposition_low_confidence_and_pending_learning_intent_are_skipped() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;

    let low = service
        .memory()
        .propose_memory_deposition_for_test(make_low_confidence_decision_for_test("default"))
        .await?;
    assert_eq!(low.state.as_str(), "skipped");
    assert_eq!(
        low.skip_reason.expect("skip reason").as_str(),
        "low_confidence"
    );

    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id,
            "remember that I prefer concise implementation plans".to_owned(),
        )
        .await?;
    let duplicate = service
        .memory()
        .propose_memory_deposition_for_test(make_explicit_user_edict_for_test(
            "Prefer concise implementation plans.",
        ))
        .await?;
    assert_eq!(duplicate.state.as_str(), "skipped");
    assert_eq!(
        duplicate.skip_reason.expect("skip reason").as_str(),
        "pending_learning_intent"
    );
    Ok(())
}

#[tokio::test]
async fn importance_proposal_skips_duplicate_pending_learning_intent() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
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
            started.session_id,
            "remember that I prefer concise implementation plans".to_owned(),
        )
        .await?;
    let memory = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "implementation plans".to_owned(),
            "Prefer concise implementation plans.".to_owned(),
        )
        .await?;

    let skipped = service
        .memory()
        .propose_memory_importance_tag_for_test(
            started.workspace_id.clone(),
            memory.memory_id,
            MemoryImportanceSignal::ExplicitUserEdict,
        )
        .await?;

    assert!(skipped.is_none());
    assert!(service
        .memory()
        .list_latest_memory_importance(&started.workspace_id, 10)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn submit_prompt_injects_user_workspace_and_session_memory_into_system_context() -> Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .remember_user_memory("user-name".to_owned(), "The user is ddxso.".to_owned())
        .await?;
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "workspace".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;
    service
        .memory()
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "current-focus".to_owned(),
            "Current milestone is p4-m1.".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id,
            "Use ddxso zen-agent p4-m1 memory context.".to_owned(),
        )
        .await?;

    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(system.contains("USER MEMORY"));
    assert!(system.contains("WORKSPACE MEMORY"));
    assert!(system.contains("SESSION MEMORY"));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_selectively_recalls_user_workspace_memory_and_preserves_session_memory(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .remember_user_memory(
            "output-preference".to_owned(),
            "Prefer concise implementation plans with verification commands.".to_owned(),
        )
        .await?;
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "unrelated-travel".to_owned(),
            "Favorite city is Paris.".to_owned(),
        )
        .await?;
    service
        .memory()
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "current-thread".to_owned(),
            "The current session is working on M2 prompt recall.".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id,
            "Please produce concise implementation plans for M2 prompt recall.".to_owned(),
        )
        .await?;

    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(system.contains("Prefer concise implementation plans"));
    assert!(system.contains("The current session is working on M2 prompt recall"));
    assert!(!system.contains("Favorite city is Paris"));

    Ok(())
}

#[tokio::test]
async fn context_service_gathers_existing_prompt_inputs_without_regression() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .remember_user_memory("pref".to_owned(), "Prefer concise plans.".to_owned())
        .await?;
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "repo".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;
    service
        .memory()
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "focus".to_owned(),
            "Current milestone is v0.8.0-m1.".to_owned(),
        )
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(
            started.session_id.clone(),
            "Use concise zen-agent v0.8.0-m1 memory context.",
        )
        .await?;

    let system = &snapshot.messages[0].content;
    assert!(system.contains("USER MEMORY"));
    assert!(system.contains("WORKSPACE MEMORY"));
    assert!(system.contains("SESSION MEMORY"));
    assert_eq!(snapshot.memory_recall_state, "ok");
    assert_eq!(snapshot.memory_recall_note, "used_selective");
    Ok(())
}

#[tokio::test]
async fn context_policy_controls_memory_recall_budget_without_changing_default() -> Result<()> {
    let default_service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let default_started = default_service.session().start_session().await?;
    for index in 0..15 {
        default_service
            .memory()
            .remember_workspace_memory(
                default_started.workspace_id.clone(),
                format!("policy recall {index:02}"),
                format!("policy recall shared term default budget item {index:02}"),
            )
            .await?;
    }

    let default_snapshot = default_service
        .build_prompt_context_snapshot_for_test(
            default_started.session_id,
            "policy recall shared term default budget",
        )
        .await?;
    assert!(default_snapshot.memory_recall_selected_count <= Some(12));
    assert_eq!(default_snapshot.memory_recall_state, "ok");

    let mut policy = ContextBudgetPolicy::legacy_default();
    policy.memory_recall_limit = 2;
    policy.memory_recall_char_budget = 128;
    let limited_service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(policy)
        .build_memory_aware()
        .await?;
    let limited_started = limited_service.session().start_session().await?;
    for index in 0..15 {
        limited_service
            .memory()
            .remember_workspace_memory(
                limited_started.workspace_id.clone(),
                format!("policy recall {index:02}"),
                format!("policy recall shared term limited budget item {index:02}"),
            )
            .await?;
    }

    let limited_snapshot = limited_service
        .build_prompt_context_snapshot_for_test(
            limited_started.session_id,
            "policy recall shared term limited budget",
        )
        .await?;
    assert!(limited_snapshot.memory_recall_selected_count <= Some(2));
    assert_eq!(limited_snapshot.memory_recall_state, "ok");
    Ok(())
}

#[tokio::test]
async fn context_snapshot_exposes_section_budget_usage_without_raw_memory() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let raw_body = "snapshot budget raw memory body should stay out of citations";
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "snapshot budget".to_owned(),
            raw_body.to_owned(),
        )
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(
            started.session_id,
            "snapshot budget raw memory body",
        )
        .await?;

    assert_eq!(snapshot.context_policy_source, "release_default");
    assert!(!snapshot.provider_window_clamped);
    assert!(!snapshot.unsafe_provider_window_override);
    assert!(snapshot.prompt_sections.iter().any(|section| {
        section.kind == "memory"
            && section.priority == "medium"
            && section.budget_source == "flat_policy"
            && section.state == "selected"
            && section.rendered_bytes > 0
    }));
    let serialized_citations = serde_json::to_string(&snapshot.memory_recall_citations)?;
    assert!(!serialized_citations.contains(raw_body));
    Ok(())
}

#[tokio::test]
async fn context_snapshot_projects_effective_policy_section_budgets() -> Result<()> {
    let mut policy = ContextBudgetPolicy::legacy_default();
    policy.memory_recall_char_budget = 128;
    policy.tool_rule_prompt_char_cap = 96;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "effective budget".to_owned(),
            "effective policy budget projection marker".to_owned(),
        )
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(started.session_id, "effective budget projection")
        .await?;

    let memory = snapshot
        .prompt_sections
        .iter()
        .find(|section| section.kind == "memory")
        .expect("memory section");
    assert_eq!(memory.budget_source, "flat_policy");
    assert_eq!(memory.budget_rendered_bytes, Some(128));
    Ok(())
}

#[tokio::test]
async fn profile_context_source_failure_is_reported_as_degraded() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_profile_recall_failing()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(started.session_id.clone(), "profile degraded".to_owned())
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 1)
        .await?;
    let context = events
        .iter()
        .find(|event| event.event_kind == "ContextSignalEmitted")
        .expect("context signal");

    assert!(context.payload_json.contains("profile_context=DEGRADED"));
    assert!(context
        .payload_json
        .contains("profile_context_note=store_error"));
    Ok(())
}

#[tokio::test]
async fn context_snapshot_exposes_pressure_controller_section_states_without_raw_memory(
) -> Result<()> {
    let mut policy = ContextBudgetPolicy::legacy_default();
    policy.max_context_units = Some(1);
    policy.section_budgets = vec![ContextSectionBudget {
        kind: "memory_evidence".to_owned(),
        priority: ContextSectionPriority::Low,
        max_rendered_bytes: Some(1),
        max_context_units: None,
    }];

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(policy)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let raw_body = format!(
        "sk-live-m3-secret {}",
        "pressure snapshot body ".repeat(200)
    );
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "pressure snapshot".to_owned(),
            raw_body.clone(),
        )
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(
            started.session_id,
            "pressure snapshot raw memory body",
        )
        .await?;
    let serialized = format!("{snapshot:?}");

    assert_eq!(
        snapshot.prompt_trace.pressure_controller_decision,
        "critical"
    );
    assert!(!snapshot.prompt_trace.dropped_sections.is_empty());
    assert!(snapshot
        .prompt_sections
        .iter()
        .any(|section| matches!(section.state.as_str(), "truncated" | "dropped")));
    assert!(!serialized.contains(&raw_body));
    Ok(())
}

#[tokio::test]
async fn diagnostics_render_pressure_and_trimming_without_raw_payloads() -> Result<()> {
    let mut policy = ContextBudgetPolicy::legacy_default();
    policy.max_context_units = Some(1);
    policy.section_budgets = vec![ContextSectionBudget {
        kind: "memory_evidence".to_owned(),
        priority: ContextSectionPriority::Low,
        max_rendered_bytes: Some(1),
        max_context_units: None,
    }];

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(policy)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let raw_body = format!(
        "diagnostics render raw payload {}",
        "memory trimming body ".repeat(120)
    );
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "pressure diagnostics".to_owned(),
            raw_body.clone(),
        )
        .await?;

    let submit_result = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "pressure diagnostics raw payload".to_owned(),
        )
        .await;
    assert!(
        submit_result
            .as_ref()
            .is_err_and(|error| error.to_string().contains("envelope_invalid")),
        "an impossible one-unit envelope must fail before provider invocation"
    );
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 32)
        .await?;
    let rendered = format!("{diagnostics:?}");

    assert_eq!(
        diagnostics.latest_context_pressure_source.as_deref(),
        Some("heuristic_estimate")
    );
    assert_eq!(
        diagnostics.latest_context_calibration_source.as_deref(),
        Some("none")
    );
    assert!(!rendered.contains(&raw_body));
    assert!(!rendered.contains("memory trimming body"));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_emits_memory_recall_and_context_pressure_trace() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .remember_user_memory("preference".to_owned(), "Prefer concise plans.".to_owned())
        .await?;
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "repo".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "Use concise zen-agent memory context.".to_owned(),
        )
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;

    let context_event = diagnostics
        .runtime_events
        .iter()
        .find(|event| event.event_kind == "ContextSignalEmitted")
        .expect("context event");

    assert!(context_event
        .payload_json
        .contains("\"used_context_units\":"));
    assert!(!context_event
        .payload_json
        .contains("\"used_context_units\":0"));
    assert!(context_event.payload_json.contains("memory=2"));
    assert!(context_event.payload_json.contains("memory_recall=ok"));
    assert!(context_event.payload_json.contains("memory_recall_count=2"));
    assert!(context_event
        .payload_json
        .contains("memory_recall_note=used_selective"));
    Ok(())
}

#[tokio::test]
async fn memory_recall_empty_context_is_explained_as_skipped() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "hello without memory".to_owned(),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;
    assert_eq!(diagnostics.memory_recall_state.as_deref(), Some("SKIPPED"));
    assert_eq!(diagnostics.memory_recall_count, Some(0));
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_recall=skipped")
            && event
                .payload_json
                .contains("memory_recall_note=no_recall_matches")
    }));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_with_unmatched_cross_scope_memory_skips_memory_without_blocking(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .remember_user_memory(
            "unrelated-preference".to_owned(),
            "Always discuss archive naming conventions.".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id.clone(),
            "Explain the current runtime health status.".to_owned(),
        )
        .await?;

    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(!system.contains("Always discuss archive naming conventions"));

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;
    assert_eq!(diagnostics.memory_recall_state.as_deref(), Some("SKIPPED"));
    assert_eq!(diagnostics.memory_recall_count, Some(0));

    Ok(())
}

#[tokio::test]
async fn memory_recall_diagnostics_explain_selected_memory_without_raw_content() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .memory()
        .remember_user_memory(
            "Output preference".to_owned(),
            "Prefer concise implementation plans token=raw-token".to_owned(),
        )
        .await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "Please use concise implementation plans.".to_owned(),
        )
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 32)
        .await?;

    let summary = diagnostics
        .latest_memory_recall_summary
        .as_deref()
        .expect("memory recall summary");
    assert!(summary.contains("scope=USER"));
    assert!(summary.contains("reason="));
    assert!(summary.contains("score="));
    assert!(!summary.contains("terms="));
    assert_eq!(diagnostics.memory_recall_citations.len(), 1);
    assert!(diagnostics.memory_recall_citations[0]
        .matched_terms
        .is_empty());
    assert!(diagnostics.memory_recall_citations[0].title.is_empty());
    assert!(!summary.contains("Prefer concise implementation plans"));
    assert!(!summary.contains("raw-token"));
    assert!(
        matches!(
            diagnostics.memory_recall_adapter_path.as_deref(),
            Some("fts") | Some("keyword_fallback") | Some("hybrid_vector_fts")
        ),
        "adapter_path={:?}",
        diagnostics.memory_recall_adapter_path
    );
    match diagnostics.memory_recall_adapter_path.as_deref() {
        Some("hybrid_vector_fts") => {
            assert_eq!(
                diagnostics.memory_recall_vector_readiness_state.as_deref(),
                Some("candidate_ready")
            );
            assert!(diagnostics
                .memory_recall_vector_candidate_count
                .is_some_and(|count| count >= 1));
        }
        _ => {
            assert!(diagnostics
                .memory_recall_vector_readiness_state
                .as_deref()
                .is_none());
            assert!(diagnostics.memory_recall_vector_candidate_count.is_none());
        }
    }
    let rendered = format!("{diagnostics:?}");
    assert!(!rendered.contains("query_vector"));
    assert!(!rendered.contains("embedding_vector"));
    Ok(())
}

#[tokio::test]
async fn on_demand_recall_uses_existing_store_and_returns_bounded_citations() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    service
        .memory()
        .remember_user_memory(
            "raw-secret-title".to_owned(),
            "Prefer concise plans secret=raw-secret".to_owned(),
        )
        .await?;
    service
        .memory()
        .remember_user_memory(
            "second match".to_owned(),
            "Concise plans should include verification.".to_owned(),
        )
        .await?;

    let projection = service
        .memory()
        .recall_memory_on_demand(on_demand_recall_input("concise plans"))
        .await?;
    let serialized = serde_json::to_string(&projection)?;

    assert_eq!(projection.state, "ok");
    assert_eq!(projection.reason, "matched");
    assert!(projection.citations.len() <= 1);
    assert!(projection.rendered_chars <= 64);
    assert!(!serialized.contains("raw-secret-title"));
    assert!(!serialized.contains("raw-secret"));
    assert!(!serialized.contains("Prefer concise plans"));
    Ok(())
}

#[tokio::test]
async fn importance_boost_reranks_only_admitted_recall_results() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let boosted = service
        .memory()
        .remember_user_memory("alpha user".to_owned(), "alpha".to_owned())
        .await?;
    let stronger_base = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "alpha workspace".to_owned(),
            "alpha".to_owned(),
        )
        .await?;

    let mut candidate = MemoryDepositionCandidate::new(
        "default".to_owned(),
        MemoryScope::User,
        MemoryDepositionKind::Preference,
        MemoryDepositionSource::ToolOutcome,
        String::new(),
        "alpha user".to_owned(),
        "alpha".to_owned(),
        "high".to_owned(),
        time::OffsetDateTime::UNIX_EPOCH,
    )?;
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(MemoryId(Uuid::parse_str(&boosted.memory_id)?));
    candidate.importance_signal = Some(MemoryImportanceSignal::ExplicitUserEdict);
    service
        .memory()
        .propose_memory_deposition_candidate_for_test(candidate)
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(started.session_id.clone(), "alpha")
        .await?;
    assert_eq!(snapshot.memory_recall_note, "used_selective");
    assert!(snapshot
        .memory_recall_top_result_breakdown
        .as_deref()
        .expect("top breakdown")
        .contains("importance_boost=8"));
    assert_eq!(
        snapshot.memory_recall_citations[0].memory_id,
        boosted.memory_id
    );

    let projection = service
        .memory()
        .recall_memory_on_demand(MemoryOnDemandRecallInput {
            workspace_id: started.workspace_id,
            session_id: None,
            query_text: "alpha".to_owned(),
            scopes: vec!["USER".to_owned(), "WORKSPACE".to_owned()],
            limit: 2,
            min_score: Some(1),
            external_scope: None,
            char_budget: 128,
        })
        .await?;

    assert_eq!(projection.citations[0].memory_id, boosted.memory_id);
    assert!(projection
        .top_result_breakdown
        .as_deref()
        .expect("on-demand breakdown")
        .contains("importance_boost=8"));
    assert!(projection
        .citations
        .iter()
        .any(|citation| citation.memory_id == stronger_base.memory_id));
    Ok(())
}

#[tokio::test]
async fn committed_importance_tag_reranks_prompt_recall_before_legacy_signal() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let low = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "Low committed importance".to_owned(),
            "alpha beta recall".to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_importance_for_test(
            started.workspace_id.clone(),
            low.memory_id.clone(),
            MemoryImportanceTag::Low,
            MemoryImportanceSignal::StableWorkspaceDecision,
        )
        .await?;
    service
        .memory()
        .commit_memory_importance_for_test(
            started.workspace_id.clone(),
            low.memory_id.clone(),
            "operator accepted".to_owned(),
        )
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(started.session_id, "alpha beta recall")
        .await?;

    assert!(snapshot
        .memory_recall_top_result_breakdown
        .as_deref()
        .expect("top breakdown")
        .contains("importance_boost=4"));
    assert_eq!(snapshot.memory_recall_citations[0].memory_id, low.memory_id);
    Ok(())
}

#[tokio::test]
async fn legacy_signal_only_importance_boost_remains_compatible() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let boosted = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "legacy boost".to_owned(),
            "legacy signal recall".to_owned(),
        )
        .await?;
    let mut candidate = MemoryDepositionCandidate::new(
        started.workspace_id.clone(),
        MemoryScope::Workspace,
        MemoryDepositionKind::Preference,
        MemoryDepositionSource::ToolOutcome,
        String::new(),
        boosted.title.clone(),
        boosted.content.clone(),
        "high".to_owned(),
        time::OffsetDateTime::UNIX_EPOCH,
    )?;
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(MemoryId(Uuid::parse_str(&boosted.memory_id)?));
    candidate.importance_signal = Some(MemoryImportanceSignal::ExplicitUserEdict);
    service
        .memory()
        .propose_memory_deposition_candidate_for_test(candidate)
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(started.session_id, "legacy signal recall")
        .await?;

    assert!(snapshot
        .memory_recall_top_result_breakdown
        .as_deref()
        .expect("top breakdown")
        .contains("importance_boost=8"));
    assert_eq!(
        snapshot.memory_recall_citations[0].memory_id,
        boosted.memory_id
    );
    Ok(())
}

#[tokio::test]
async fn accepted_workspace_tool_rules_use_dedicated_prompt_cap() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for index in 0..17 {
        let memory = service
            .memory()
            .remember_workspace_memory(
                started.workspace_id.clone(),
                if index == 0 {
                    "lowestpriorityrule".to_owned()
                } else {
                    format!("tool rule {index:02}")
                },
                format!(
                    "tool rule {index:02}: prefer native tool routing with bounded diagnostics {}",
                    "x".repeat(80)
                ),
            )
            .await?;
        let mut candidate = accepted_tool_rule_candidate(&started.workspace_id, &memory.memory_id);
        candidate.updated_at += time::Duration::seconds(index);
        service
            .memory()
            .propose_memory_deposition_candidate_for_test(candidate)
            .await?;
    }

    let excluded_user_rule = service
        .memory()
        .remember_user_memory(
            "user tool rule".to_owned(),
            "user-scoped tool rule must not be projected".to_owned(),
        )
        .await?;
    let mut user_candidate =
        accepted_tool_rule_candidate(&started.workspace_id, &excluded_user_rule.memory_id);
    user_candidate.scope = MemoryScope::User;
    service
        .memory()
        .propose_memory_deposition_candidate_for_test(user_candidate)
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(
            started.session_id.clone(),
            "plain unmatched prompt",
        )
        .await?;
    let system = &snapshot.messages[0].content;

    assert_eq!(snapshot.tool_rule_projection_state, "ok");
    assert_eq!(snapshot.tool_rule_projection_count, 16);
    assert!(snapshot.tool_rule_projection_rendered_chars <= 768);
    assert!(snapshot.tool_rule_projection_truncated);
    assert_eq!(snapshot.tool_rule_projection_note, "used_tool_rules");
    assert!(system.contains("WORKSPACE TOOL RULES"));
    assert!(!system.contains("user-scoped tool rule must not be projected"));

    let recalled = service
        .build_prompt_context_snapshot_for_test(started.session_id, "lowestpriorityrule")
        .await?;
    assert_eq!(recalled.tool_rule_projection_count, 16);
    assert!(!recalled.messages[0].content.contains("lowestpriorityrule"));
    assert_eq!(recalled.memory_recall_selected_count, Some(0));
    assert!(recalled.memory_recall_citations.is_empty());
    Ok(())
}

#[tokio::test]
async fn tool_rule_projection_excludes_ids_from_selective_memory_section() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let rule_text = "tool-rule-alpha: use native.fs.search before fallback scans";
    let rule = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "tool-rule-alpha".to_owned(),
            rule_text.to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_deposition_candidate_for_test(accepted_tool_rule_candidate(
            &started.workspace_id,
            &rule.memory_id,
        ))
        .await?;
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "ordinary fallback scans".to_owned(),
            "ordinary-memory-beta: fallback scans require bounded diagnostics".to_owned(),
        )
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(
            started.session_id,
            "tool-rule-alpha fallback scans",
        )
        .await?;
    let system = &snapshot.messages[0].content;

    assert_eq!(snapshot.tool_rule_projection_count, 1);
    assert_eq!(system.matches(rule_text).count(), 1);
    assert_eq!(snapshot.memory_recall_selected_count, Some(1));
    assert_eq!(snapshot.memory_recall_citations.len(), 1);
    assert_ne!(
        snapshot.memory_recall_citations[0].memory_id,
        rule.memory_id
    );
    assert!(!snapshot
        .memory_recall_summary
        .as_deref()
        .unwrap_or_default()
        .contains(&rule.memory_id));
    let tool_rules = system.find("WORKSPACE TOOL RULES").expect("tool rules");
    let memory = system.find("Known memory blocks:").expect("memory");
    assert!(tool_rules < memory);
    Ok(())
}

#[tokio::test]
async fn capped_tool_rule_cannot_reenter_through_memory_or_citations() -> Result<()> {
    let mut budget = ContextBudgetPolicy::legacy_default();
    budget.tool_rule_prompt_char_cap = 96;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(budget)
        .with_memory_deposition_policy(MemoryDepositionPolicy {
            enabled: true,
            ..Default::default()
        })
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    for index in 0..2 {
        let rule = service
            .memory()
            .remember_workspace_memory(
                started.workspace_id.clone(),
                format!("rule {index}"),
                format!("dedicatedrule {index} {} cap_tail_{index}", "x".repeat(150)),
            )
            .await?;
        service
            .memory()
            .propose_memory_deposition_candidate_for_test(accepted_tool_rule_candidate(
                &started.workspace_id,
                &rule.memory_id,
            ))
            .await?;
    }
    let snapshot = service
        .build_prompt_context_snapshot_for_test(started.session_id, "dedicatedrule")
        .await?;
    assert!(snapshot.tool_rule_projection_truncated);
    assert_eq!(snapshot.tool_rule_projection_count, 2);
    assert!(snapshot.messages[0]
        .content
        .contains("WORKSPACE TOOL RULES"));
    assert!(!snapshot.messages[0].content.contains("cap_tail_"));
    assert_eq!(snapshot.memory_recall_selected_count, Some(0));
    assert!(snapshot.memory_recall_citations.is_empty());
    assert!(snapshot.memory_recall_summary.is_none());
    Ok(())
}

#[tokio::test]
async fn on_demand_recall_zero_match_is_skipped_not_error() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;

    let projection = service
        .memory()
        .recall_memory_on_demand(on_demand_recall_input("missing recall value"))
        .await?;

    assert_eq!(projection.state, "skipped");
    assert_eq!(projection.reason, "no_matches");
    assert!(projection.citations.is_empty());
    assert_eq!(projection.rendered_chars, 0);
    Ok(())
}

#[tokio::test]
async fn on_demand_recall_validation_failure_explains_contract_without_echoing_input() -> Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    for scope in ["task", "session", "profile", "token=private-scope"] {
        let mut input = on_demand_recall_input("token=private-query");
        input.scopes = vec![scope.to_owned()];
        let projection = service
            .memory()
            .recall_memory_on_demand(input)
            .await?;
        assert_eq!(projection.state, "degraded");
        assert_eq!(projection.reason, "validation_failed");
        assert_eq!(
            projection.degraded_reason.as_deref(),
            Some("validation_failed")
        );
        assert!(projection.citations.is_empty());
        assert_eq!(projection.selected_count, 0);
        assert!(projection.zero_match_bucket.is_none());
        let summary = projection
            .summary
            .as_deref()
            .expect("actionable validation summary");
        for expected in ["USER", "WORKSPACE", "SESSION", "512", "20", "8192"] {
            assert!(
                summary.contains(expected),
                "missing contract detail: {expected}"
            );
        }
        assert!(summary.contains("not executed"));
        let serialized = serde_json::to_string(&projection)?;
        assert!(!serialized.contains("private-query"));
        assert!(!serialized.contains("private-scope"));
        assert!(!serialized.contains("no_matches"));
    }
    Ok(())
}

#[tokio::test]
async fn on_demand_recall_store_failure_is_degraded_not_raw_error() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_recall_failing()
        .await?;

    let projection = service
        .memory()
        .recall_memory_on_demand(on_demand_recall_input("concise plans"))
        .await?;
    let serialized = serde_json::to_string(&projection)?;

    assert_eq!(projection.state, "degraded");
    assert_eq!(projection.reason, "store_unavailable");
    assert!(projection.citations.is_empty());
    assert!(!serialized.contains("fault injected"));
    Ok(())
}

#[tokio::test]
async fn memory_recall_failure_does_not_block_current_turn() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_recall_failing()
        .await?;
    let started = service.session().start_session().await?;

    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "hello despite memory failure".to_owned(),
        )
        .await?;

    assert_eq!(submitted.task_lifecycle_state, "COMPLETED");
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;
    assert!(diagnostics
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_recall=degraded")));
    Ok(())
}

#[tokio::test]
async fn long_session_uses_projection_and_continues_when_memory_recall_degrades() -> Result<()> {
    let db_url = temp_sqlite_database_url("v031-m2-long-session-memory-degraded");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        service
            .session()
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    drop(service);

    let degraded = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_recall_failing()
        .await?;
    let captured = degraded
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(system.contains("COMPRESSED CONTEXT"));
    assert!(system.contains("projection=persisted"));

    let diagnostics = degraded
        .session()
        .inspect_session(started.session_id, 0, 128)
        .await?;
    assert_eq!(diagnostics.memory_recall_state.as_deref(), Some("DEGRADED"));
    assert_eq!(
        diagnostics.recovery_projection_state.as_deref(),
        Some("PERSISTED")
    );
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event
                .payload_json
                .contains("memory_recall_note=fallback_without_memory")
    }));
    Ok(())
}

#[tokio::test]
async fn working_memory_partition_dedupes_and_survives_primary_recall_failure() -> Result<()> {
    let mut policy = zen_agent_domain::ContextBudgetPolicy::default();
    policy.working_memory_enabled = true;
    policy.working_memory_limit = 3;
    policy.working_memory_char_budget = 256;
    policy.working_memory_key_prefix = "working.user.".to_owned();

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(policy)
        .build_memory_recall_failing()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .remember_user_memory(
            "working.user.current_project".to_owned(),
            "Zen Agent M4".to_owned(),
        )
        .await?;
    let duplicate = service
        .memory()
        .remember_user_memory(
            "working.user.current_project".to_owned(),
            "Zen Agent M4 duplicate".to_owned(),
        )
        .await?;
    service
        .memory()
        .remember_user_memory(
            "working.user.next_step".to_owned(),
            "finish guarded summarizer".to_owned(),
        )
        .await?;
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "working.user.workspace_should_not_match".to_owned(),
            "wrong scope".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id.clone(),
            "use working memory".to_owned(),
        )
        .await?;
    let system = zen_agent_app::combined_system_message_content(&captured);

    assert!(system.contains("WORKING MEMORY"));
    assert!(system.contains("Zen Agent M4 duplicate"));
    assert!(!system.contains("Zen Agent M4:"));
    assert!(system.contains("finish guarded summarizer"));
    assert!(!system.contains("wrong scope"));
    assert_eq!(system.matches(&duplicate.memory_id).count(), 1);

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 20)
        .await?;
    assert_eq!(diagnostics.memory_recall_state.as_deref(), Some("DEGRADED"));
    assert_eq!(diagnostics.working_memory_selected_count, Some(2));
    assert_eq!(diagnostics.working_memory_state.as_deref(), Some("ok"));
    Ok(())
}

#[tokio::test]
async fn working_memory_partition_keeps_latest_record_for_duplicate_key() -> Result<()> {
    let mut policy = zen_agent_domain::ContextBudgetPolicy::default();
    policy.working_memory_enabled = true;
    policy.working_memory_limit = 3;
    policy.working_memory_char_budget = 256;
    policy.working_memory_key_prefix = "working.user.".to_owned();

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(policy)
        .build_memory_recall_failing()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .remember_user_memory(
            "working.user.current_project".to_owned(),
            "old project value".to_owned(),
        )
        .await?;
    let latest = service
        .memory()
        .remember_user_memory(
            "working.user.current_project".to_owned(),
            "latest project value".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id,
            "use latest working memory".to_owned(),
        )
        .await?;
    let system = zen_agent_app::combined_system_message_content(&captured);

    assert!(system.contains("WORKING MEMORY"));
    assert!(system.contains("latest project value"));
    assert!(system.contains(&latest.memory_id));
    assert!(!system.contains("old project value"));
    Ok(())
}

#[tokio::test]
async fn memory_write_session_lookup_failure_remains_terminal() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(started.session_id, "hello".to_owned())
        .await?;

    let error = service
        .memory()
        .attempt_session_memory_write_for_test(
            Uuid::new_v4().to_string(),
            submitted.task_id,
            "post-turn".to_owned(),
            "content".to_owned(),
        )
        .await
        .expect_err("missing session should be terminal");

    assert!(error.to_string().contains("session not found"));
    Ok(())
}

#[tokio::test]
async fn memory_create_redacts_secret_like_values_before_persistence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;

    let stored = service
        .memory()
        .remember_user_memory(
            "api_key=raw-title".to_owned(),
            "Use sk-live-m3-secret token=raw-token secret=raw-secret".to_owned(),
        )
        .await?;

    assert!(stored.title.contains("api_key=[REDACTED]"));
    assert!(stored.content.contains("[REDACTED]"));
    assert!(!stored.content.contains("sk-live-m3-secret"));
    assert!(!stored.content.contains("raw-token"));
    assert!(!stored.content.contains("raw-secret"));
    Ok(())
}

#[tokio::test]
async fn memory_evidence_ingest_redacts_secret_like_values_before_persistence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let evidence = service
        .memory()
        .ingest_memory_evidence_for_test(
            started.session_id,
            None,
            "tool output token=raw-token sk-live-m3-secret".to_owned(),
        )
        .await?;

    assert!(evidence.normalized_content.contains("[REDACTED]"));
    assert!(!evidence.normalized_content.contains("raw-token"));
    assert!(!evidence.normalized_content.contains("sk-live-m3-secret"));
    assert_eq!(evidence.review_state, "ACCEPTED");
    assert_eq!(evidence.lifecycle_state, "ADMITTED");
    Ok(())
}

#[tokio::test]
async fn tool_output_projection_ingests_admitted_bounded_memory_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "use a tool to echo hello".to_owned(),
        )
        .await?;

    let chunks = service
        .memory()
        .list_memory_evidence_for_session(started.session_id.clone(), 10)
        .await?;
    assert!(chunks.iter().any(|chunk| {
        chunk.source_kind == "TOOL_OUTPUT_PROJECTION"
            && chunk.lifecycle_state == "ADMITTED"
            && chunk.review_state == "ACCEPTED"
            && chunk.normalized_content.contains("hello")
            && chunk.normalized_content.len() <= 1200
    }));
    Ok(())
}

#[tokio::test]
async fn learning_intent_route_result_ingests_memory_evidence_source() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "remember that I prefer concise implementation plans".to_owned(),
        )
        .await?;
    let intent = service
        .learning()
        .list_learning_intents(
            started.workspace_id.clone(),
            Some("PENDING_REVIEW".to_owned()),
            10,
        )
        .await?
        .into_iter()
        .next()
        .expect("learning intent");
    let approved = service
        .learning()
        .review_learning_intent(
            intent.learning_intent_id,
            "APPROVED".to_owned(),
            "operator".to_owned(),
            "approve for memory evidence".to_owned(),
        )
        .await?
        .expect("approved");
    service
        .learning()
        .route_learning_intent(
            approved.learning_intent_id,
            "operator".to_owned(),
            "route to profile".to_owned(),
        )
        .await?;

    let chunks = service
        .memory()
        .list_memory_evidence_for_session(started.session_id, 10)
        .await?;
    assert!(chunks.iter().any(|chunk| {
        chunk.source_kind == "LEARNING_INTENT_ROUTE_RESULT"
            && chunk.normalized_content.contains("PROFILE_FACT")
    }));
    Ok(())
}

#[tokio::test]
async fn malformed_or_empty_source_is_dropped_not_injected() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Dropped evidence".to_owned(),
            success_criteria: "Dropped evidence stays out of prompt.".to_owned(),
            stewardship_scope: "memory evidence".to_owned(),
        })
        .await?;

    let dropped = service
        .memory()
        .ingest_memory_evidence_for_test(
            started.session_id.clone(),
            Some(goal.goal_id.clone()),
            "   \n\n\t  ".to_owned(),
        )
        .await?;
    assert_eq!(dropped.lifecycle_state, "DROPPED");

    let chunks = service
        .memory()
        .list_memory_evidence_for_session(started.session_id.clone(), 10)
        .await?;
    assert!(chunks
        .iter()
        .all(|chunk| chunk.chunk_id != dropped.chunk_id));

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "hello".to_owned())
        .await?;
    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(!system.contains("MEMORY EVIDENCE SUMMARY"));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn make_memory_deposition_candidate_for_test(workspace_id: &str) -> MemoryDepositionCandidate {
    MemoryDepositionCandidate::new(
        workspace_id.to_owned(),
        MemoryScope::Workspace,
        MemoryDepositionKind::ToolRule,
        MemoryDepositionSource::ToolOutcome,
        "tool:native.fs.grep".to_owned(),
        "Use rg for repository searches.".to_owned(),
        "Repeated grep failures indicate rg is the stable search tool.".to_owned(),
        "high".to_owned(),
        time::OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid deposition candidate")
}

fn accepted_tool_rule_candidate(workspace_id: &str, memory_id: &str) -> MemoryDepositionCandidate {
    let mut candidate = MemoryDepositionCandidate::new(
        workspace_id.to_owned(),
        MemoryScope::Workspace,
        MemoryDepositionKind::ToolRule,
        MemoryDepositionSource::ToolOutcome,
        format!("tool:native.fs.search:{memory_id}"),
        format!("Use native.fs.search first for {memory_id}."),
        format!("Repeated tool usage established this workspace rule for {memory_id}."),
        "high".to_owned(),
        time::OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid tool rule candidate");
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(MemoryId(
        Uuid::parse_str(memory_id).expect("memory id should be a uuid"),
    ));
    candidate
}

fn make_explicit_user_edict_for_test(
    content: &str,
) -> zen_agent_app::MemoryDepositionProposalInput {
    zen_agent_app::MemoryDepositionProposalInput {
        workspace_id: "default".to_owned(),
        scope: MemoryScope::User,
        signal: MemoryImportanceSignal::ExplicitUserEdict,
        rule_sub_key: None,
        title: "Explicit user preference".to_owned(),
        content: content.to_owned(),
        confidence_label: "high".to_owned(),
        source_event_ids: Vec::new(),
        source_sequence_start: None,
        source_sequence_end: None,
    }
}

fn make_low_confidence_decision_for_test(
    workspace_id: &str,
) -> zen_agent_app::MemoryDepositionProposalInput {
    zen_agent_app::MemoryDepositionProposalInput {
        workspace_id: workspace_id.to_owned(),
        scope: MemoryScope::Workspace,
        signal: MemoryImportanceSignal::StableWorkspaceDecision,
        rule_sub_key: None,
        title: "Low confidence decision".to_owned(),
        content: "Maybe prefer this workspace decision.".to_owned(),
        confidence_label: "low".to_owned(),
        source_event_ids: Vec::new(),
        source_sequence_start: None,
        source_sequence_end: None,
    }
}

fn make_stable_workspace_decision_for_test(
    workspace_id: &str,
) -> zen_agent_app::MemoryDepositionProposalInput {
    zen_agent_app::MemoryDepositionProposalInput {
        workspace_id: workspace_id.to_owned(),
        scope: MemoryScope::Workspace,
        signal: MemoryImportanceSignal::StableWorkspaceDecision,
        rule_sub_key: None,
        title: "Stable workspace decision".to_owned(),
        content: "Use SQLite deposition evidence tables before committed memory writes.".to_owned(),
        confidence_label: "high".to_owned(),
        source_event_ids: Vec::new(),
        source_sequence_start: None,
        source_sequence_end: None,
    }
}
