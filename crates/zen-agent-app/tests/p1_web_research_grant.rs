use anyhow::Result;
use time::{macros::datetime, Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::retrieval_test_support::{
    VerifiedWebResearchTurn, WebResearchCoverage, WebResearchSources,
};
use zen_agent_domain::{
    SessionId, SessionLifecycleState, SessionRecord, UserId, WebFetchInput, WebResearchGrant,
    WebResearchGrantLimits, WebResearchGrantStatus, WebResearchScope, WorkspaceId,
};
use zen_agent_ports::{
    ResearchCallKey, RuntimeEventStorePort, SessionStorePort, WebResearchGrantStorePort,
};

const NOW: OffsetDateTime = datetime!(2026-12-11 00:00 UTC);

#[path = "support/v0221_runtime.rs"]
mod runtime;
#[allow(dead_code)]
#[path = "support/session_workspace.rs"]
mod session_workspace;

#[tokio::test]
async fn verified_research_turn_dispatches_and_expired_or_wrong_ingress_uses_approval() -> Result<()>
{
    use zen_agent_adapters::StaticPersonalPolicyEvaluator;
    use zen_agent_app::{SubmitPromptInput, TrustedIngressContext};
    use zen_agent_domain::{ExecutionOrigin, PolicyDecision, ScopedApprovalRequestId, TaskId};
    use zen_agent_ports::{ApprovalAuthorityStorePort, PolicyEvaluatorPort, ToolCallStorePort};

    let cache_directory = tempfile::tempdir()?;
    let cache_path = cache_directory.path().join("research-cache.sqlite3");
    let fixture = runtime::RuntimeFixture::build(vec![
        runtime::search_response(),
        runtime::http::FixtureResponse::json(serde_json::json!({
            "results":[{"url":"https://docs.rs/guide","raw_content":"Relevant paragraph. ".repeat(400)}],
            "failed_results":[]
        })),
    ], runtime::http::config(2097152), None, |deps| async move { deps.with_immutable_research_fixture().with_web_result_cache_database(&cache_path).await }).await?;
    let initial = fixture.search(r#"{"query":"reference"}"#).await?;
    let request_id = initial.approval_request_id.unwrap();
    let binding = fixture
        .policy_authority
        .get_policy_tool_binding(&ScopedApprovalRequestId::parse(&request_id)?)
        .await?
        .unwrap();
    let web: serde_json::Value =
        serde_json::from_str(binding.web_binding_json.as_deref().unwrap())?;
    let revision = StaticPersonalPolicyEvaluator::new()
        .web_research_policy_revision(&PolicyDecision::require_approval_with_sandbox(
            "native.web.search",
            "fixture",
            "WEB_RETRIEVAL",
        ))
        .unwrap()
        .to_owned();
    fixture
        .app
        .task()
        .respond_approval(request_id, "deny".into(), "fixture setup".into())
        .await?;

    let loopback = "127.0.0.1:43109".parse()?;
    for (origin, valid_time, expected_charges) in [
        (ExecutionOrigin::RemoteHttp, true, 0),
        (ExecutionOrigin::LocalInteractive, false, 0),
        (ExecutionOrigin::LocalInteractive, true, 1),
    ] {
        let session = fixture.app.session().start_session().await?;
        let session_id = SessionId(Uuid::parse_str(&session.session_id)?);
        let record = fixture.store.get_session(&session_id).await?.unwrap();
        let scope = WebResearchScope {
            workspace_id: WorkspaceId(record.workspace_id),
            session_id,
            owner_id: record.owner_id,
        };
        let now = OffsetDateTime::now_utc();
        fixture
            .store
            .create_web_research_grant(
                &scope,
                &WebResearchGrantLimits {
                    credit_cap: 2,
                    include_domains: vec!["docs.rs".into()],
                    ..Default::default()
                },
                web["config_digest"].as_str().unwrap(),
                &revision,
                now,
            )
            .await?;
        let app = &fixture.app;
        let submit = |prompt_text: String| {
            let session_id = session.session_id.clone();
            let scope = scope.clone();
            async move {
                let turn_id = Uuid::new_v4().to_string();
                let proof = VerifiedWebResearchTurn::for_fixture(
                    scope,
                    turn_id.clone(),
                    origin,
                    if valid_time {
                        now + Duration::minutes(1)
                    } else {
                        now - Duration::seconds(1)
                    },
                );
                let ingress =
                    TrustedIngressContext::local_loopback_control_plane(loopback, Some(loopback))?
                        .with_verified_web_research_turn_for_fixture(proof);
                app.session()
                    .submit_prompt_from_ingress(
                        SubmitPromptInput {
                            session_id,
                            turn_id: Some(turn_id),
                            prompt_text,
                            skill_names: vec![],
                        },
                        ingress,
                    )
                    .await
            }
        };
        let result = submit(r#"tool:native.web.search {"query":"reference"}"#.into()).await?;
        assert_eq!(result.approval_request_id.is_some(), expected_charges == 0);
        if expected_charges > 0 {
            let extract = submit(r#"tool:native.web.fetch {"urls":["https://docs.rs/guide"],"focus":{"query":"topic"},"max_output_bytes":4096}"#.into()).await?;
            assert!(extract.approval_request_id.is_none());
            let records = fixture
                .store
                .list_task_tool_calls(&TaskId(Uuid::parse_str(&extract.task_id)?))
                .await?;
            let output: serde_json::Value =
                serde_json::from_str(records[0].output_json.as_deref().unwrap())?;
            let cursor = output["next_cursor"]
                .as_str()
                .expect("focused page has a cursor");
            let page = submit(format!(
                "tool:native.web.fetch {}",
                serde_json::json!({"cursor":cursor,"max_output_bytes":4096})
            ))
            .await?;
            assert!(page.approval_request_id.is_none());

            for prompt in [
                r#"tool:native.web.search {"query":"reference"}"#,
                r#"tool:native.web.fetch {"urls":["https://docs.rs/guide"],"focus":{"query":"topic"},"max_output_bytes":4096}"#,
            ] {
                let hit = submit(prompt.into()).await?;
                assert!(hit.approval_request_id.is_none());
                let records = fixture
                    .store
                    .list_task_tool_calls(&TaskId(Uuid::parse_str(&hit.task_id)?))
                    .await?;
                let output: serde_json::Value =
                    serde_json::from_str(records[0].output_json.as_deref().unwrap())?;
                assert_eq!(output["usage"]["cache"]["hit"], true);
                assert_eq!(output["usage"]["budget_charged_credits"], 0);
                assert_eq!(output["dispatched"], false);
            }

            let fallback =
                submit(r#"tool:native.web.search {"query":"over remaining credit"}"#.into())
                    .await?;
            assert_eq!(fallback.task_lifecycle_state, "WAITING_APPROVAL");
            let request_id =
                ScopedApprovalRequestId::parse(&fallback.approval_request_id.unwrap())?;
            let ordinary = fixture
                .policy_authority
                .get_policy_tool_binding(&request_id)
                .await?
                .unwrap();
            assert!(ordinary.web_binding_json.is_some());
            let events = fixture.store.list_session_events(&scope.session_id).await?;
            assert!(events.iter().any(|event| {
                event.event_kind == zen_agent_domain::RuntimeEventKind::WebResearchGrantChanged
                    && event.payload_json.contains("web.grant_exhausted_credits")
            }));
            assert!(fixture
                .store
                .unfinished_web_research_calls()
                .await?
                .is_empty());
        }
        let current = fixture
            .store
            .current_web_research_grant(&scope, OffsetDateTime::now_utc())
            .await?
            .unwrap();
        assert_eq!(current.credits_used, expected_charges * 2);
        assert_eq!(current.calls_used, expected_charges * 5);
    }
    assert_eq!(fixture.http.request_count(), 2);
    assert_eq!(
        fixture.http.requests()[0].body["include_domains"],
        serde_json::json!(["docs.rs"])
    );
    assert_eq!(fixture.http.requests()[1].body["query"], "topic");
    Ok(())
}

#[tokio::test]
async fn unverified_ingress_cannot_use_an_active_research_grant() -> Result<()> {
    use std::sync::atomic::Ordering;
    use zen_agent_app::{SubmitPromptInput, TrustedIngressContext};
    use zen_agent_domain::{InteractionKind, ScopedApprovalRequestId};
    use zen_agent_ports::ApprovalAuthorityStorePort;

    let fixture = runtime::RuntimeFixture::start(vec![]).await?;
    let baseline = fixture.search(r#"{"query":"reference"}"#).await?;
    let request_id = baseline.approval_request_id.unwrap();
    let binding = fixture
        .policy_authority
        .get_policy_tool_binding(&ScopedApprovalRequestId::parse(&request_id)?)
        .await?
        .unwrap();
    let original_web_binding: serde_json::Value =
        serde_json::from_str(binding.web_binding_json.as_deref().unwrap())?;
    let config_digest = original_web_binding["config_digest"].as_str().unwrap();
    fixture
        .app
        .task()
        .respond_approval(request_id, "deny".into(), "fixture setup".into())
        .await?;

    let loopback = "127.0.0.1:43109".parse()?;
    for (ingress, restricted_mobile) in [
        (TrustedIngressContext::scheduler(), false),
        (TrustedIngressContext::remote_http(), true),
        (
            TrustedIngressContext::local_loopback_control_plane(loopback, Some(loopback))?,
            false,
        ),
    ] {
        let session = fixture.app.session().start_session().await?;
        let session_id = SessionId(Uuid::parse_str(&session.session_id)?);
        let record = fixture.store.get_session(&session_id).await?.unwrap();
        let scope = WebResearchScope {
            workspace_id: WorkspaceId(record.workspace_id),
            session_id,
            owner_id: record.owner_id,
        };
        let now = OffsetDateTime::now_utc();
        let grant = fixture
            .store
            .create_web_research_grant(
                &scope,
                &WebResearchGrantLimits::default(),
                config_digest,
                "fixture-policy",
                now,
            )
            .await?;

        let outcome = fixture
            .app
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.session_id,
                    turn_id: None,
                    prompt_text: r#"tool:native.web.search {"query":"reference"}"#.into(),
                    skill_names: vec![],
                },
                ingress.with_interaction_capabilities(vec![
                    InteractionKind::Question,
                    InteractionKind::PlanReview,
                ]),
            )
            .await;
        if restricted_mobile {
            assert_eq!(outcome.unwrap_err().to_string(), "remote.tool.not_allowed");
        } else {
            let waiting = outcome?;
            assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
            let binding = fixture
                .policy_authority
                .get_policy_tool_binding(&ScopedApprovalRequestId::parse(
                    &waiting.approval_request_id.unwrap(),
                )?)
                .await?
                .unwrap();
            assert!(binding.web_binding_json.is_some());
        }
        assert_eq!(
            fixture
                .store
                .current_web_research_grant(&scope, now)
                .await?,
            Some(grant)
        );
    }
    assert_eq!(fixture.http.request_count(), 0);
    assert_eq!(fixture.pool.secrets.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn authenticated_team_http_keeps_policy_approval_and_deny_with_an_active_grant() -> Result<()>
{
    use std::sync::Arc;
    use zen_agent_adapters::TavilyWebRetrieval;
    use zen_agent_app::{
        retrieval_test_support::check_web_admission, workspace::WorkspaceService, RuntimeBuilder,
        RuntimeWebRetrievalDeps, SubmitPromptInput, TrustedIngressContext,
    };
    use zen_agent_domain::{
        ActorContext, ApprovalTtlPolicy, ExecutionOrigin, InteractionKind, OrgRole, ProjectId,
        ProjectRole, SandboxProfile, TeamProject, TeamUser,
    };
    use zen_agent_ports::{TeamIdentityStorePort, ToolExecutionContext};

    let http = runtime::http::TavilyFixture::start(vec![])?;
    let pool = runtime::RuntimePool::ready();
    let config = runtime::http::config(2_097_152);
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        config.clone(),
        pool.clone(),
        &http.endpoint(),
    )?);
    for deny in [false, true] {
        let temp = tempfile::tempdir()?;
        let db = Arc::new(
            SqliteRuntimeStateStore::connect_v0200_fenced(
                &temp.path().join("state.db"),
                ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
            )
            .await?,
        );
        let user = TeamUser {
            user_id: UserId(Uuid::new_v4()),
            display_name: "Team member".into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        db.create_user(&user).await?;
        let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
        let project = TeamProject {
            project_id: ProjectId(Uuid::new_v4()),
            name: "Research".into(),
            enabled: true,
        };
        db.create_project(&project).await?;
        db.set_project_member(&project.project_id, &user.user_id, ProjectRole::Developer)
            .await?;
        let root = temp.path().join("workspaces");
        let workspace = Arc::new(
            WorkspaceService::new(db.clone(), root.clone())?
                .with_session_containers(Arc::new(session_workspace::FakeContainer::default())),
        );
        let bound_workspace = workspace
            .create_owned_workspace(&actor, "Research", Some(&project.project_id))
            .await?;
        let session = workspace
            .create_session(&actor, Some(&bound_workspace.workspace_id), None)
            .await?;
        let policy_path = temp.path().join("risk-policy.toml");
        let mut policy =
            include_str!("../../../packaging/policies/team-risk-policy.toml").to_owned();
        if deny {
            policy.push_str("\n[tools.\"native.web.search\"]\ndecision = \"deny\"\n");
        }
        std::fs::write(&policy_path, policy)?;
        let app = RuntimeBuilder::sqlite_defaults()
            .with_workspace_root(root)
            .with_sqlite_runtime_state_store((*db).clone())
            .with_team_enforced(true)
            .with_team_risk_policy_path(policy_path)
            .with_session_workspace(workspace)
            .with_web_retrieval_deps(RuntimeWebRetrievalDeps::new(
                config.clone(),
                port.clone(),
                pool.clone(),
            ))
            .build()
            .await?;
        let input = r#"{"query":"reference"}"#;
        let (config_digest, _, _) = check_web_admission(
            Some(config.profile().clone()),
            pool.clone(),
            ToolExecutionContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: Uuid::new_v4().to_string(),
                authorization_root: session.authorization_root.clone(),
                working_directory: session.working_directory.clone(),
                sandbox_profile: SandboxProfile::web_retrieval(),
            },
            "native.web.search",
            input,
        )
        .await?;
        let scope = WebResearchScope {
            workspace_id: WorkspaceId(session.workspace_id),
            session_id: session.session_id.clone(),
            owner_id: user.user_id,
        };
        let now = OffsetDateTime::now_utc();
        let grant = db
            .create_web_research_grant(
                &scope,
                &WebResearchGrantLimits::default(),
                &config_digest,
                &app.team_policy_summary().unwrap().revision,
                now,
            )
            .await?;
        let result = app
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.session_id.0.to_string(),
                    turn_id: None,
                    prompt_text: format!("tool:native.web.search {input}"),
                    skill_names: vec![],
                },
                TrustedIngressContext::remote_http()
                    .with_actor(actor)?
                    .with_interaction_capabilities(vec![InteractionKind::Question]),
            )
            .await;
        if deny {
            assert_eq!(
                result.unwrap_err().to_string(),
                "policy rejected tool: native.web.search"
            );
        } else {
            let result = result?;
            assert_eq!(result.task_lifecycle_state, "WAITING_APPROVAL");
            assert!(result.approval_request_id.is_some());
        }
        assert_eq!(
            db.current_web_research_grant(&scope, now).await?,
            Some(grant)
        );
    }
    assert_eq!(http.request_count(), 0);
    Ok(())
}

#[tokio::test]
async fn runtime_restart_restores_dispatched_credits_and_releases_queued_work() -> Result<()> {
    use std::sync::Arc;
    use zen_agent_adapters::{TavilyWebRetrieval, ValidatedWebConfig};
    use zen_agent_app::{
        retrieval_test_support::runtime_web_usage, RuntimeBuilder, RuntimeWebRetrievalDeps,
    };

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}/runtime.db",
        temp.path().display().to_string().replace('\\', "/")
    );
    let db = SqliteRuntimeStateStore::connect(&url).await?;
    let scope = session(&db).await?;
    let old_scope = session(&db).await?;
    let now = OffsetDateTime::now_utc();
    let limits = WebResearchGrantLimits::default();
    let old_time = now - Duration::hours(3);
    let expired = db
        .create_web_research_grant(&old_scope, &limits, "profile", "policy", old_time)
        .await?;
    let active = db
        .create_web_research_grant(&scope, &limits, "profile", "policy", now)
        .await?;
    let completed = ResearchCallKey::new("turn", "completed");
    let interrupted = ResearchCallKey::new("turn", "interrupted");
    let queued = ResearchCallKey::new("turn", "queued");
    db.reserve_web_research_call(&expired, &completed, &[4], old_time)
        .await?;
    db.commit_web_research_dispatch(&expired, &completed, 0, &|| Ok(old_time))
        .await?;
    db.reserve_web_research_call(&active, &completed, &[1], now)
        .await?;
    db.commit_web_research_dispatch(&active, &completed, 0, &|| Ok(now))
        .await?;
    db.release_web_research_call(&active, &completed).await?;
    db.reserve_web_research_call(&active, &interrupted, &[2, 4], now)
        .await?;
    db.commit_web_research_dispatch(&active, &interrupted, 0, &|| Ok(now))
        .await?;
    db.reserve_web_research_call(&active, &queued, &[3], now)
        .await?;
    drop(db);

    let http = runtime::http::TavilyFixture::start(vec![])?;
    let pool = runtime::RuntimePool::ready();
    let mut config = runtime::http::config(2_097_152).profile().clone();
    config.session_credit_limit = 3;
    config.runtime_credit_limit = 3;
    let config = ValidatedWebConfig::try_from(&config)?;
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        config.clone(),
        pool.clone(),
        &http.endpoint(),
    )?);
    for _ in 0..2 {
        let db = SqliteRuntimeStateStore::connect(&url).await?;
        let (builder, _) = RuntimeBuilder::sqlite_defaults()
            .with_workspace_root(temp.path().to_path_buf())
            .with_sqlite_runtime_state_store(db.clone())
            .with_web_retrieval_deps(RuntimeWebRetrievalDeps::new(
                config.clone(),
                port.clone(),
                pool.clone(),
            ))
            .with_in_memory_policy_approval_for_test()
            .await?;
        let app = builder.build().await?;
        let (retained, _) =
            runtime_web_usage(&app, &scope.workspace_id.0, &scope.session_id.0.to_string());
        assert_eq!((retained.session_used, retained.runtime_used), (3, 3));
        assert!(db.unfinished_web_research_calls().await?.is_empty());
        assert!(
            !db.commit_web_research_dispatch(&active, &interrupted, 0, &|| Ok(now))
                .await?
        );
        assert!(db
            .commit_web_research_dispatch(&active, &interrupted, 1, &|| Ok(now))
            .await
            .is_err());
        db.reserve_web_research_call(&active, &queued, &[4, 3], now)
            .await?;
        db.release_web_research_call(&active, &queued).await?;

        let user_session = app.session().start_session().await?;
        let waiting = app
            .session()
            .submit_prompt(
                user_session.session_id,
                r#"tool:native.web.search {"query":"approved call at the runtime cap"}"#.into(),
            )
            .await?;
        let error = app
            .task()
            .respond_approval(
                waiting.approval_request_id.unwrap(),
                "approve".into(),
                "confirm the runtime cap still applies".into(),
            )
            .await
            .expect_err("restored dispatches exhaust the runtime cap");
        assert!(error.to_string().contains("web.budget_exhausted"));
    }
    assert_eq!(http.request_count(), 0);
    Ok(())
}

#[test]
fn fetch_coverage_binds_exact_urls_to_actor_and_grant() -> Result<()> {
    let scope = WebResearchScope {
        workspace_id: WorkspaceId("workspace".into()),
        session_id: SessionId(Uuid::new_v4()),
        owner_id: UserId::local_single_user(),
    };
    let limits = WebResearchGrantLimits {
        include_domains: vec!["EXAMPLE.COM.".into()],
        exclude_domains: vec!["private.example.com".into()],
        ..Default::default()
    };
    let grant = WebResearchGrant::new(scope.clone(), limits.clone(), 1, "cfg", "policy", NOW)?;
    let coverage = || WebResearchCoverage {
        scope: &scope,
        interactive_verified: true,
        config_digest: "cfg",
        policy_revision: "policy",
        now: NOW,
    };
    let sources = WebResearchSources::default();
    sources.register_delivered(
        &grant,
        [
            "https://example.com/a?retained=1",
            "https://private.example.com/a",
        ],
        NOW,
    );
    let input = |url| -> WebFetchInput {
        WebFetchInput::Initial {
            extract: serde_json::from_value(serde_json::json!({"urls":[url]})).unwrap(),
            max_output_bytes: 4096,
        }
    };
    let allowed = input("https://EXAMPLE.COM/a?retained=1");
    coverage().fetch(&grant, &sources, &allowed)?;
    for (url, reason) in [
        (
            "https://example.com/b?retained=1",
            "web.url_not_from_results",
        ),
        (
            "https://example.com/a?retained=2",
            "web.url_not_from_results",
        ),
        ("https://private.example.com/a", "web.domain_out_of_scope"),
        (
            "https://example.com.foreign.org/a",
            "web.domain_out_of_scope",
        ),
    ] {
        assert_eq!(
            coverage()
                .fetch(&grant, &sources, &input(url))
                .unwrap_err()
                .reason_code(),
            reason
        );
    }
    let replacement = WebResearchGrant::new(scope.clone(), limits, 2, "cfg", "policy", NOW)?;
    assert_eq!(
        coverage()
            .fetch(&replacement, &sources, &allowed)
            .unwrap_err()
            .reason_code(),
        "web.url_not_from_results"
    );
    let other_actor = WebResearchScope {
        owner_id: UserId(Uuid::new_v4()),
        ..scope.clone()
    };
    for (state, reason) in [
        (
            WebResearchCoverage {
                scope: &other_actor,
                ..coverage()
            },
            "web.actor_mismatch",
        ),
        (
            WebResearchCoverage {
                interactive_verified: false,
                ..coverage()
            },
            "web.origin_not_interactive",
        ),
        (
            WebResearchCoverage {
                config_digest: "different",
                ..coverage()
            },
            "web.config_changed",
        ),
        (
            WebResearchCoverage {
                policy_revision: "different",
                ..coverage()
            },
            "web.policy_changed",
        ),
        (
            WebResearchCoverage {
                now: grant.expires_at,
                ..coverage()
            },
            "web.grant_expired",
        ),
    ] {
        assert_eq!(
            state
                .fetch(&grant, &sources, &allowed)
                .unwrap_err()
                .reason_code(),
            reason
        );
    }
    let unusable = WebResearchGrant {
        status: WebResearchGrantStatus::Revoked,
        ..grant.clone()
    };
    assert_eq!(
        coverage()
            .fetch(&unusable, &sources, &allowed)
            .unwrap_err()
            .reason_code(),
        "web.grant_revoked"
    );
    sources.clear_grant(&grant);
    sources.register_delivered(&grant, ["https://example.com/a?retained=1"], NOW);
    assert_eq!(
        coverage()
            .fetch(&grant, &sources, &allowed)
            .unwrap_err()
            .reason_code(),
        "web.url_not_from_results"
    );
    Ok(())
}

#[test]
fn search_requires_depth_query_and_effective_domain_coverage() -> Result<()> {
    let scope = WebResearchScope {
        workspace_id: WorkspaceId("workspace".into()),
        session_id: SessionId(Uuid::new_v4()),
        owner_id: UserId::local_single_user(),
    };
    let limits = WebResearchGrantLimits {
        include_domains: vec!["example.com".into()],
        exclude_domains: vec!["private.example.com".into()],
        ..Default::default()
    };
    let grant = WebResearchGrant::new(scope.clone(), limits, 1, "cfg", "policy", NOW)?;
    let coverage = WebResearchCoverage {
        scope: &scope,
        interactive_verified: true,
        config_digest: "cfg",
        policy_revision: "policy",
        now: NOW,
    };
    for (input, reason) in [
        (
            serde_json::json!({"query":"research","search_depth":"advanced"}),
            "web.advanced_not_granted",
        ),
        (
            serde_json::json!({"queries":["research","中".repeat(171)]}),
            "web.query_too_long",
        ),
        (
            serde_json::json!({"query":"research","include_domains":["foreign.example.org"]}),
            "web.domain_out_of_scope",
        ),
    ] {
        assert_eq!(
            coverage
                .search(&grant, serde_json::from_value(input)?)
                .unwrap_err()
                .reason_code(),
            reason
        );
    }
    let narrowed = coverage.search(
        &grant,
        serde_json::from_value(serde_json::json!({
            "query":"research","include_domains":["docs.example.com","foreign.example.org"]
        }))?,
    )?;
    assert_eq!(narrowed.include_domains, vec!["docs.example.com"]);
    assert_eq!(narrowed.exclude_domains, vec!["private.example.com"]);
    Ok(())
}

async fn session(db: &SqliteRuntimeStateStore) -> Result<WebResearchScope> {
    let scope = WebResearchScope {
        workspace_id: WorkspaceId("research-workspace".into()),
        session_id: SessionId(Uuid::new_v4()),
        owner_id: UserId::local_single_user(),
    };
    let root = std::env::current_dir()?;
    db.create_session(SessionRecord {
        owner_id: scope.owner_id.clone(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: scope.session_id.clone(),
        workspace_id: scope.workspace_id.0.clone(),
        authorization_root: root.clone(),
        working_directory: root,
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: NOW,
        updated_at: NOW,
    })
    .await?;
    Ok(scope)
}

#[test]
fn grant_limits_accept_inclusive_bounds_and_reject_outliers() {
    for (limit, valid) in [(0, false), (1, true), (20, true), (21, false)] {
        assert_eq!(
            WebResearchGrantLimits {
                credit_cap: limit,
                ..Default::default()
            }
            .normalized()
            .is_ok(),
            valid
        );
    }
    for (limit, valid) in [(0, false), (1, true), (50, true), (51, false)] {
        assert_eq!(
            WebResearchGrantLimits {
                call_cap: limit,
                ..Default::default()
            }
            .normalized()
            .is_ok(),
            valid
        );
    }
    for (limit, valid) in [(4, false), (5, true), (120, true), (121, false)] {
        assert_eq!(
            WebResearchGrantLimits {
                ttl_minutes: limit,
                ..Default::default()
            }
            .normalized()
            .is_ok(),
            valid
        );
    }
}

#[tokio::test]
async fn expires_and_replaces_grant_without_allowing_a_stale_revoke() -> Result<()> {
    let db = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let scope = session(&db).await?;
    let limits = WebResearchGrantLimits {
        ttl_minutes: 5,
        ..Default::default()
    };
    let first = db
        .create_web_research_grant(&scope, &limits, "profile-a", "policy-a", NOW)
        .await?;
    assert!(db
        .create_web_research_grant(&scope, &limits, "profile-a", "policy-a", NOW)
        .await
        .is_err());
    let new_time = NOW + Duration::minutes(5);
    assert_eq!(
        db.current_web_research_grant(&scope, new_time)
            .await?
            .unwrap()
            .status,
        WebResearchGrantStatus::Expired
    );
    let next = db
        .create_web_research_grant(&scope, &limits, "profile-a", "policy-a", new_time)
        .await?;
    assert_ne!(first.grant_id, next.grant_id);
    assert!(next.authorization_revision > first.authorization_revision);
    assert!(db
        .revoke_web_research_grant(
            &scope,
            first.grant_id,
            first.authorization_revision,
            new_time
        )
        .await
        .is_err());
    assert_eq!(
        db.current_web_research_grant(&scope, new_time)
            .await?
            .unwrap()
            .grant_id,
        next.grant_id
    );
    let revoked = db
        .revoke_web_research_grant(&scope, next.grant_id, next.authorization_revision, new_time)
        .await?;
    assert_eq!(revoked.status, WebResearchGrantStatus::Revoked);
    assert_eq!(
        db.revoke_web_research_grant(&scope, next.grant_id, next.authorization_revision, new_time)
            .await?,
        revoked
    );
    let foreign = WebResearchScope {
        owner_id: UserId(Uuid::new_v4()),
        ..scope
    };
    assert!(db
        .current_web_research_grant(&foreign, new_time)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn budget_compare_and_set_and_idempotent_child_dispatch_survive_reopen() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("runtime.db")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let db = SqliteRuntimeStateStore::connect(&url).await?;
    let scope = session(&db).await?;
    let grant = db
        .create_web_research_grant(
            &scope,
            &WebResearchGrantLimits {
                credit_cap: 3,
                call_cap: 2,
                ..Default::default()
            },
            "profile-a",
            "policy-a",
            NOW,
        )
        .await?;
    let first = ResearchCallKey::new("turn-a", "tool-a");
    let second = ResearchCallKey::new("turn-b", "tool-b");
    let gate = tokio::sync::Barrier::new(2);
    let (left, right) = tokio::join!(
        async {
            gate.wait().await;
            db.reserve_web_research_call(&grant, &first, &[1, 1], NOW)
                .await
        },
        async {
            gate.wait().await;
            db.reserve_web_research_call(&grant, &second, &[1, 1], NOW)
                .await
        },
    );
    let reserved = match (left, right) {
        (Ok(_), Err(error)) => {
            assert_eq!(error.to_string(), "web.grant_exhausted_credits");
            &first
        }
        (Err(error), Ok(_)) => {
            assert_eq!(error.to_string(), "web.grant_exhausted_credits");
            &second
        }
        other => panic!("expected one eligible reservation: {other:?}"),
    };
    assert!(
        db.commit_web_research_dispatch(&grant, reserved, 0, &|| Ok(NOW))
            .await?
    );
    assert!(
        !db.commit_web_research_dispatch(&grant, reserved, 0, &|| Ok(NOW))
            .await?
    );
    drop(db);
    let db = SqliteRuntimeStateStore::connect(&url).await?;
    let pending = db.unfinished_web_research_calls().await?;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].dispatched_credits, vec![(0, 1)]);
    db.release_web_research_call(&grant, reserved).await?;
    db.release_web_research_call(&grant, reserved).await?;
    let after = db.current_web_research_grant(&scope, NOW).await?.unwrap();
    assert_eq!((after.credits_used, after.calls_used), (1, 1));
    assert_eq!(after.authorization_revision, grant.authorization_revision);
    assert!(after.ledger_revision > grant.ledger_revision);
    assert!(db.unfinished_web_research_calls().await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn zero_credit_publication_and_revocation_follow_the_same_ledger() -> Result<()> {
    let db = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let scope = session(&db).await?;
    let grant = db
        .create_web_research_grant(
            &scope,
            &WebResearchGrantLimits {
                credit_cap: 1,
                call_cap: 2,
                ..Default::default()
            },
            "profile-a",
            "policy-a",
            NOW,
        )
        .await?;
    let first = ResearchCallKey::new("turn-a", "one");
    let second = ResearchCallKey::new("turn-b", "two");
    db.reserve_web_research_call(&grant, &first, &[1], NOW)
        .await?;
    db.commit_web_research_dispatch(&grant, &first, 0, &|| Ok(NOW))
        .await?;
    db.release_web_research_call(&grant, &first).await?;
    db.reserve_web_research_call(&grant, &second, &[], NOW)
        .await?;
    assert!(
        db.commit_web_research_publication(&grant, &second, &|| Ok(NOW))
            .await?
    );
    assert!(
        !db.commit_web_research_publication(&grant, &second, &|| Ok(NOW))
            .await?
    );
    let after = db.current_web_research_grant(&scope, NOW).await?.unwrap();
    assert_eq!((after.credits_used, after.calls_used), (1, 2));
    assert_eq!(after.status, WebResearchGrantStatus::Exhausted);
    assert_eq!(
        db.reserve_web_research_call(&grant, &ResearchCallKey::new("turn-c", "three"), &[], NOW)
            .await
            .unwrap_err()
            .to_string(),
        "web.grant_exhausted_calls"
    );
    Ok(())
}

#[tokio::test]
async fn revocation_fences_pending_dispatch_and_preserves_committed_usage() -> Result<()> {
    let db = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let scope = session(&db).await?;
    let grant = db
        .create_web_research_grant(
            &scope,
            &WebResearchGrantLimits::default(),
            "profile-a",
            "policy-a",
            NOW,
        )
        .await?;
    let call = ResearchCallKey::new("turn-a", "search");
    db.reserve_web_research_call(&grant, &call, &[1, 1], NOW)
        .await?;
    assert!(
        db.commit_web_research_dispatch(&grant, &call, 0, &|| Ok(NOW))
            .await?
    );
    db.revoke_web_research_grant(&scope, grant.grant_id, grant.authorization_revision, NOW)
        .await?;
    let error = db
        .commit_web_research_dispatch(&grant, &call, 1, &|| Ok(NOW))
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "web.grant_revoked");
    db.release_web_research_call(&grant, &call).await?;
    let terminal = db.current_web_research_grant(&scope, NOW).await?.unwrap();
    assert_eq!((terminal.credits_used, terminal.calls_used), (1, 1));
    let events = db.list_session_events(&scope.session_id).await?;
    assert_eq!(events.len(), 3);
    for (event, reason) in events.iter().zip([
        "web.grant_created",
        "web.grant_dispatch_committed",
        "web.grant_revoked",
    ]) {
        assert_eq!(event.event_kind.as_str(), "WebResearchGrantChanged");
        let payload: serde_json::Value = serde_json::from_str(&event.payload_json)?;
        assert_eq!(payload["reason_code"], reason);
        assert!(!event.payload_json.contains("profile-a"));
        assert!(!event.payload_json.contains("policy-a"));
    }
    let dispatch: serde_json::Value = serde_json::from_str(&events[1].payload_json)?;
    assert_eq!(dispatch["grant_id"], grant.grant_id.to_string());
    assert_eq!(dispatch["dispatch"]["turn_id"], call.turn_id);
    assert_eq!(dispatch["dispatch"]["tool_call_id"], call.tool_call_id);
    assert_eq!(dispatch["dispatch"]["child_index"], 0);
    assert_eq!(dispatch["dispatch"]["charged_credits"], 1);
    Ok(())
}

#[tokio::test]
async fn queued_paid_and_zero_credit_commits_recheck_expiration_after_writer_wait() -> Result<()> {
    use sqlx::Connection;
    use std::{
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        task::Poll,
    };

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}/expiry.db",
        temp.path().display().to_string().replace('\\', "/")
    );
    let db = SqliteRuntimeStateStore::connect(&url).await?;
    let mut writer = sqlx::SqliteConnection::connect(&url).await?;
    for estimates in [&[1][..], &[][..]] {
        let scope = session(&db).await?;
        let grant = db
            .create_web_research_grant(
                &scope,
                &WebResearchGrantLimits::default(),
                "profile",
                "policy",
                NOW,
            )
            .await?;
        let call = ResearchCallKey::new("turn", "queued");
        db.reserve_web_research_call(&grant, &call, estimates, NOW)
            .await?;
        let tx = writer.begin_with("BEGIN IMMEDIATE").await?;
        let expired = AtomicBool::new(false);
        let read_now = || {
            if expired.load(Ordering::SeqCst) {
                grant.expires_at
            } else {
                NOW
            }
        };
        let commit = async {
            if estimates.is_empty() {
                db.commit_web_research_publication(&grant, &call, &|| Ok(read_now()))
                    .await
            } else {
                db.commit_web_research_dispatch(&grant, &call, 0, &|| Ok(read_now()))
                    .await
            }
        };
        tokio::pin!(commit);
        assert!(matches!(futures::poll!(&mut commit), Poll::Pending));
        expired.store(true, Ordering::SeqCst);
        tx.commit().await?;
        assert_eq!(commit.await.unwrap_err().to_string(), "web.grant_expired");

        let checks = AtomicUsize::new(0);
        let expires_before_commit = || {
            if checks.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(NOW)
            } else {
                Ok(grant.expires_at)
            }
        };
        let outcome = if estimates.is_empty() {
            db.commit_web_research_publication(&grant, &call, &expires_before_commit)
                .await
        } else {
            db.commit_web_research_dispatch(&grant, &call, 0, &expires_before_commit)
                .await
        };
        assert_eq!(outcome.unwrap_err().to_string(), "web.grant_expired");

        if !estimates.is_empty() {
            let input_digest = "a".repeat(64);
            let policy_at_admission = WebResearchCoverage {
                scope: &scope,
                interactive_verified: true,
                config_digest: "profile",
                policy_revision: "policy",
                now: NOW,
            };
            let proof = VerifiedWebResearchTurn::for_fixture(
                scope.clone(),
                call.turn_id.clone(),
                zen_agent_domain::ExecutionOrigin::LocalInteractive,
                NOW + Duration::minutes(1),
            );
            let credential = policy_at_admission.bind_call(
                &proof,
                &grant,
                call.clone(),
                input_digest.clone(),
            )?;
            let validated = AtomicBool::new(false);
            let policy_guard = || {
                let policy_revision = if validated.swap(true, Ordering::SeqCst) {
                    "changed"
                } else {
                    "policy"
                };
                let live = WebResearchCoverage {
                    policy_revision,
                    ..policy_at_admission
                };
                credential.recheck(&live, &proof, &call, &input_digest)
            };
            let outcome = db
                .commit_web_research_dispatch(
                    credential.grant(),
                    credential.key(),
                    0,
                    &policy_guard,
                )
                .await;
            assert_eq!(outcome.unwrap_err().to_string(), "web.policy_changed");
        }
        let retained = db
            .current_web_research_grant(&scope, grant.expires_at)
            .await?
            .unwrap();
        assert_eq!((retained.credits_used, retained.calls_used), (0, 0));
        assert_eq!(db.list_session_events(&scope.session_id).await?.len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn dispatch_cannot_commit_without_its_audit_event() -> Result<()> {
    use sqlx::Connection;

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}/audit.db",
        temp.path().display().to_string().replace('\\', "/")
    );
    let db = SqliteRuntimeStateStore::connect(&url).await?;
    let scope = session(&db).await?;
    let grant = db
        .create_web_research_grant(
            &scope,
            &WebResearchGrantLimits::default(),
            "profile",
            "policy",
            NOW,
        )
        .await?;
    let call = ResearchCallKey::new("turn", "pending");
    db.reserve_web_research_call(&grant, &call, &[1], NOW)
        .await?;
    let mut raw = sqlx::SqliteConnection::connect(&url).await?;
    sqlx::query(
        "CREATE TRIGGER refuse_research_dispatch BEFORE INSERT ON runtime_events
         WHEN json_extract(NEW.payload_json,'$.reason_code')='web.grant_dispatch_committed'
         BEGIN SELECT RAISE(ABORT,'fixture.commit_audit_unavailable'); END",
    )
    .execute(&mut raw)
    .await?;

    let error = db
        .commit_web_research_dispatch(&grant, &call, 0, &|| Ok(NOW))
        .await
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("fixture.commit_audit_unavailable"));
    let after = db.current_web_research_grant(&scope, NOW).await?.unwrap();
    assert_eq!((after.credits_used, after.calls_used), (0, 0));
    let pending = db.unfinished_web_research_calls().await?;
    assert_eq!(pending.len(), 1);
    assert!(pending[0].dispatched_credits.is_empty());

    sqlx::query("DROP TRIGGER refuse_research_dispatch")
        .execute(&mut raw)
        .await?;
    assert!(
        db.commit_web_research_dispatch(&grant, &call, 0, &|| Ok(NOW))
            .await?
    );
    assert!(
        !db.commit_web_research_dispatch(&grant, &call, 0, &|| Ok(NOW))
            .await?
    );
    assert_eq!(db.list_session_events(&scope.session_id).await?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn database_without_grant_tables_preserves_existing_sessions_on_upgrade() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("legacy.db")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let db = SqliteRuntimeStateStore::connect(&url).await?;
    let scope = session(&db).await?;
    drop(db);
    let mut raw = <sqlx::SqliteConnection as sqlx::Connection>::connect(&url).await?;
    for table in [
        "web_research_children",
        "web_research_calls",
        "web_research_grants",
    ] {
        sqlx::query(&format!("DROP TABLE {table}"))
            .execute(&mut raw)
            .await?;
    }
    drop(raw);
    let db = SqliteRuntimeStateStore::connect(&url).await?;
    assert!(db.current_web_research_grant(&scope, NOW).await?.is_none());
    assert!(db.get_session(&scope.session_id).await?.is_some());
    db.create_web_research_grant(
        &scope,
        &WebResearchGrantLimits::default(),
        "profile-a",
        "policy-a",
        NOW,
    )
    .await?;
    Ok(())
}
