use anyhow::Result;
use time::{macros::datetime, Duration, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::{ResearchRunCall, ResearchRunKey, ResearchRunStorePort};

#[path = "support/v0221_runtime.rs"]
mod web_fixture;

const NOW: OffsetDateTime = datetime!(2026-12-11 00:00 UTC);
const URL: &str = "https://example.com/reference";

fn key(task: &str) -> ResearchRunKey {
    ResearchRunKey {
        workspace_id: "workspace".into(),
        owner_id: "owner".into(),
        session_id: "session".into(),
        task_id: task.into(),
        turn_id: format!("turn-{task}"),
        child_authority: None,
        resume_lease: None,
    }
}

fn code(error: anyhow::Error, expected: &str) {
    assert_eq!(
        error
            .downcast_ref::<RetrievalError>()
            .unwrap()
            .reason_code(),
        expected
    );
}

#[tokio::test]
async fn racing_batches_cannot_overspend_and_committed_parts_cannot_replay() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let key = key("task");
    store.start_research_run(&key, NOW).await?;
    let kind = ResearchRunCall::Search { query_count: 4 };
    let estimates = [2; 4];
    let (left, right) = tokio::join!(
        store.reserve_research_run_call(&key, "left", &kind, &estimates, NOW),
        store.reserve_research_run_call(&key, "right", &kind, &estimates, NOW)
    );
    let call = match (left, right) {
        (Ok(()), Err(error)) => {
            code(error, "research.budget_exhausted");
            "left"
        }
        (Err(error), Ok(())) => {
            code(error, "research.budget_exhausted");
            "right"
        }
        result => panic!("expected one reservation, got {result:?}"),
    };
    assert!(
        store
            .commit_research_run_part(&key, call, 0, &|| Ok(NOW))
            .await?
    );
    assert!(
        !store
            .commit_research_run_part(&key, call, 0, &|| Ok(NOW))
            .await?
    );
    store.release_research_run_call(&key, call).await?;
    assert!(
        !store
            .commit_research_run_part(&key, call, 1, &|| Ok(NOW))
            .await?
    );
    let usage = store.get_research_run(&key).await?.unwrap();
    assert_eq!(
        (
            usage.rounds_used,
            usage.reserved_units,
            usage.dispatched_units
        ),
        (1, 0, 2)
    );
    assert!(store
        .reserve_research_run_call(&key, call, &kind, &estimates, NOW)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn extraction_is_scoped_and_a_full_budget_still_allows_continuation() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let owner = key("task");
    let other = key("other");
    for run in [&owner, &other] {
        store.start_research_run(run, NOW).await?;
        store
            .reserve_research_run_call(
                run,
                "search",
                &ResearchRunCall::Search { query_count: 4 },
                &[2; 4],
                NOW,
            )
            .await?;
        for part in 0..4 {
            assert!(
                store
                    .commit_research_run_part(run, "search", part, &|| Ok(NOW))
                    .await?
            );
        }
    }
    store
        .record_research_search_sources(&owner, "search", &[URL.into()])
        .await?;
    let extract = ResearchRunCall::Extract {
        urls: vec![URL.into()],
    };
    code(
        store
            .reserve_research_run_call(&other, "extract", &extract, &[0], NOW)
            .await
            .unwrap_err(),
        "research.source_out_of_scope",
    );
    store
        .reserve_research_run_call(&owner, "extract", &extract, &[0], NOW)
        .await?;
    store
        .record_research_extract_snapshot(&owner, "extract", "snapshot")
        .await?;
    let continuation = ResearchRunCall::Continue {
        snapshot_id: "snapshot".into(),
    };
    code(
        store
            .reserve_research_run_call(&owner, "second-extract", &extract, &[0], NOW)
            .await
            .unwrap_err(),
        "research.round_limit",
    );
    for index in 0..4 {
        store
            .reserve_research_run_call(&owner, &format!("page-{index}"), &continuation, &[], NOW)
            .await?;
    }
    code(
        store
            .reserve_research_run_call(&owner, "page-4", &continuation, &[], NOW)
            .await
            .unwrap_err(),
        "research.round_limit",
    );
    Ok(())
}

#[tokio::test]
async fn recovery_keeps_steps_and_spent_units_and_releases_queued_parts() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("research.sqlite3");
    let url = format!("sqlite://{}", path.display()).replace('\\', "/");
    let key = key("task");
    {
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        store.start_research_run(&key, NOW).await?;
        for step in 1..=9 {
            assert_eq!(store.advance_research_model_step(&key, NOW).await?, step);
        }
        store
            .reserve_research_run_call(
                &key,
                "search",
                &ResearchRunCall::Search { query_count: 3 },
                &[2; 3],
                NOW,
            )
            .await?;
        assert!(
            store
                .commit_research_run_part(&key, "search", 0, &|| Ok(NOW))
                .await?
        );
        code(
            store
                .commit_research_run_part(&key, "search", 1, &|| Ok(NOW + Duration::minutes(30)))
                .await
                .unwrap_err(),
            "research.deadline",
        );
    }
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    store
        .recover_research_runs(NOW + Duration::minutes(31))
        .await?;
    assert!(
        !store
            .commit_research_run_part(&key, "search", 2, &|| Ok(NOW))
            .await?
    );
    store
        .start_research_run(&key, NOW + Duration::minutes(1))
        .await?;
    assert_eq!(store.advance_research_model_step(&key, NOW).await?, 10);
    code(
        store
            .advance_research_model_step(&key, NOW)
            .await
            .unwrap_err(),
        "research.round_limit",
    );
    let usage = store.get_research_run(&key).await?.unwrap();
    assert_eq!(
        (
            usage.rounds_used,
            usage.reserved_units,
            usage.dispatched_units
        ),
        (1, 0, 2)
    );
    assert_eq!(usage.expires_at, NOW + Duration::minutes(30));
    Ok(())
}

#[tokio::test]
async fn recovery_leaves_live_runs_untouched_and_releases_only_expired_ones() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let live = key("live");
    store.start_research_run(&live, NOW).await?;
    store
        .reserve_research_run_call(
            &live,
            "search",
            &ResearchRunCall::Search { query_count: 2 },
            &[2; 2],
            NOW,
        )
        .await?;
    let expired = key("expired");
    let started = NOW - Duration::minutes(31);
    store.start_research_run(&expired, started).await?;
    store
        .reserve_research_run_call(
            &expired,
            "search",
            &ResearchRunCall::Search { query_count: 2 },
            &[2; 2],
            started,
        )
        .await?;

    // A second runtime on the same database must not release the live run's parts.
    store.recover_research_runs(NOW).await?;
    assert_eq!(
        store.get_research_run(&live).await?.unwrap().reserved_units,
        4
    );
    assert!(
        store
            .commit_research_run_part(&live, "search", 0, &|| Ok(NOW))
            .await?
    );
    assert_eq!(
        store.get_research_run(&live).await?.unwrap().reserved_units,
        2
    );

    // The crashed run is expired: its dangling reservation is released, and a late
    // commit is refused by the deadline check before it can move any units.
    let usage = store.get_research_run(&expired).await?.unwrap();
    assert_eq!((usage.reserved_units, usage.dispatched_units), (0, 0));
    code(
        store
            .commit_research_run_part(&expired, "search", 0, &|| Ok(NOW))
            .await
            .unwrap_err(),
        "research.deadline",
    );
    assert_eq!(
        store.get_research_run(&expired).await?.unwrap().reserved_units,
        0
    );
    Ok(())
}

#[derive(Clone, Default)]
struct SearchThenFinish(std::sync::Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl zen_agent_ports::ChatModelPort for SearchThenFinish {
    async fn complete(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> Result<zen_agent_domain::ChatCompletionResult> {
        use std::sync::atomic::Ordering;
        use zen_agent_domain::{
            ChatCompletionOutcome, ChatCompletionResult, ModelMessage, ModelToolCall,
        };
        let index = self.0.fetch_add(1, Ordering::SeqCst);
        assert!(request
            .tools
            .iter()
            .all(|tool| matches!(tool.name.as_str(), "native.web.search" | "native.web.fetch")));
        let outcome = match index {
            0 => ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "approved-search".into(),
                    tool_name: "native.web.search".into(),
                    arguments_json: r#"{"queries":["reference","guide"]}"#.into(),
                }],
            },
            1 => {
                assert!(request
                    .messages
                    .iter()
                    .any(|message| message.content.contains("https://docs.rs/guide")));
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        r#"{"claims":[],"conflicts":[],"gaps":["An extracted reference is needed."]}"#,
                    ),
                }
            }
            _ => panic!("unexpected additional model step"),
        };
        Ok(ChatCompletionResult { outcome })
    }
}

#[tokio::test]
async fn explicit_bundled_skill_keeps_approval_and_resumes_the_same_run() -> Result<()> {
    exercise_explicit_bundled_skill(true).await
}

#[tokio::test]
async fn disabled_workflow_refuses_explicit_skill_before_model_or_dispatch() -> Result<()> {
    exercise_explicit_bundled_skill(false).await
}

async fn exercise_explicit_bundled_skill(enabled: bool) -> Result<()> {
    use std::sync::Arc;
    use zen_agent_adapters::{FilesystemSkillCatalog, TavilyWebRetrieval, ValidatedWebConfig};
    use zen_agent_app::{RuntimeBuilder, RuntimeWebRetrievalDeps};
    use zen_agent_ports::SessionStorePort;

    let directory = tempfile::tempdir()?;
    let package = directory.path().join("skills/web-research");
    std::fs::create_dir_all(&package)?;
    std::fs::write(
        package.join("SKILL.md"),
        include_str!("../../../examples/skills/web-research/SKILL.md"),
    )?;
    let catalog = FilesystemSkillCatalog::new(
        directory.path().join("profile"),
        directory.path().join("skills"),
    );
    let database = format!(
        "sqlite://{}",
        directory.path().join("runtime.sqlite3").display()
    )
    .replace('\\', "/");
    let store = SqliteRuntimeStateStore::connect(&database).await?;
    let http = web_fixture::http::TavilyFixture::start(vec![
        web_fixture::search_response(),
        web_fixture::search_response(),
    ])?;
    let pool = web_fixture::RuntimePool::ready();
    let mut profile = web_fixture::http::config(2097152).profile().clone();
    profile.research_workflow_enabled = enabled;
    let config = ValidatedWebConfig::try_from(&profile)?;
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        config.clone(),
        pool.clone(),
        &http.endpoint(),
    )?);
    let builder = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database)
        .with_workspace_root(directory.path().to_path_buf())
        .with_sqlite_runtime_state_store(store.clone())
        .with_credential_pool(pool.clone())
        .with_web_retrieval_deps(RuntimeWebRetrievalDeps::new(config, port, pool));
    let (builder, _) = builder.with_in_memory_policy_approval_for_test().await?;
    let model = SearchThenFinish::default();
    let app = builder
        .build_with_chat_model_and_extension_catalog(model.clone(), catalog)
        .await?;
    let session_id = app.session().start_session().await?.session_id;
    let session = store
        .get_session(&zen_agent_domain::SessionId(uuid::Uuid::parse_str(
            &session_id,
        )?))
        .await?
        .unwrap();
    let waiting = app
        .session()
        .submit_prompt_with_skills(
            session_id.clone(),
            "Research the reference.".into(),
            vec!["web-research".into()],
        )
        .await;
    if !enabled {
        assert_eq!(
            waiting.err().unwrap().to_string(),
            "research.workflow_disabled"
        );
        assert_eq!(model.0.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(http.request_count(), 0);
        return Ok(());
    }
    let waiting = waiting?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(http.request_count(), 0);
    let key = ResearchRunKey {
        workspace_id: session.workspace_id,
        owner_id: session.owner_id.0.to_string(),
        session_id,
        task_id: waiting.task_id.clone(),
        turn_id: waiting.turn_id,
        child_authority: None,
        resume_lease: None,
    };
    let before = store.get_research_run(&key).await?.unwrap();
    assert_eq!((before.model_steps_used, before.dispatched_units), (1, 0));
    let approved = app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "fixture approval".into(),
        )
        .await?;
    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(approved.task_id, key.task_id);
    assert_eq!(http.request_count(), 2);
    let after = store.get_research_run(&key).await?.unwrap();
    assert_eq!(
        (
            after.model_steps_used,
            after.rounds_used,
            after.dispatched_units
        ),
        (2, 1, 2)
    );
    assert_eq!(after.started_at, before.started_at);
    Ok(())
}
