use super::{tavily_fixture, ParallelResearchModel, QUOTE, WAITING};
use anyhow::{Context, Result};
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use time::OffsetDateTime;
use tokio_stream::StreamExt;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;
use zen_agent_adapters::{mobile_access::sqlite::SqliteAccessStore, SqliteRuntimeStateStore};
use zen_agent_app::{team_auth::TeamAuthService, workspace::WorkspaceService, RuntimeBuilder};
use zen_agent_core::SubagentProfileConfig;
use zen_agent_domain::{
    ActorContext, ApprovalTtlPolicy, ExecutionOrigin, OrgRole, ProjectId, ProjectRole,
    SubagentState, TeamProject, TeamUser, TeamUserQuotaPatch, UserId,
};
use zen_agent_ports::{
    ClaimChild, ClaimResearchResume, SubagentRunStorePort, TaskEventStorePort,
    TeamGovernanceChange, TeamIdentityStorePort,
};
use zen_agent_service::team_auth::{router, TeamIngress};

#[path = "../../../../crates/zen-agent-app/tests/support/session_workspace.rs"]
#[allow(dead_code)]
mod session_workspace;

const ORIGIN: &str = "https://zen.internal.example.com";

async fn account(
    store: &Arc<SqliteRuntimeStateStore>,
    name: &str,
    role: OrgRole,
) -> Result<(ActorContext, String)> {
    let user = store
        .create_user(&TeamUser {
            user_id: UserId(Uuid::new_v4()),
            display_name: name.into(),
            org_role: role,
            enabled: true,
        })
        .await?;
    let auth = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let code = auth
        .issue_pairing_code(user.user_id, None, Some("cli"), name, Some(300))
        .await?;
    let token = auth
        .redeem_pairing_code(&code.pairing_code, "cli", name)
        .await?
        .token;
    Ok((
        ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp),
        token,
    ))
}

fn request(method: &str, path: &str, token: &str, input: Option<Value>) -> Result<Request<Body>> {
    let body = input.map(|input| input.to_string()).unwrap_or_default();
    Ok(Request::builder()
        .method(method)
        .uri(path)
        .header("host", ORIGIN.trim_start_matches("https://"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("content-length", body.len())
        .body(Body::from(body))?)
}

async fn json_request(
    api: &Router,
    method: &str,
    path: &str,
    token: &str,
    input: Option<Value>,
) -> Result<(StatusCode, Value)> {
    let response = api
        .clone()
        .oneshot(request(method, path, token, input)?)
        .await?;
    let status = response.status();
    Ok((
        status,
        serde_json::from_slice(&to_bytes(response.into_body(), 128 * 1024).await?)?,
    ))
}

async fn next_event(
    events: &mut axum::body::BodyDataStream,
    kind: &str,
    other_task: Option<&str>,
) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(frame) = events.next().await {
            let frame = frame?;
            for line in std::str::from_utf8(&frame)?.lines() {
                let Some(data) = line.strip_prefix("data: ") else {
                    continue;
                };
                let event: Value = serde_json::from_str(data)?;
                if event["event_type"] == kind {
                    let payload: Value = serde_json::from_str(
                        event["payload_json"].as_str().context("SSE payload")?,
                    )?;
                    if other_task.is_none_or(|task| payload["task_id"] != task) {
                        return Ok(payload);
                    }
                }
            }
        }
        anyhow::bail!("Team SSE closed before {kind}")
    })
    .await
    .with_context(|| format!("waiting for Team {kind}"))?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn team_owner_receives_the_resumed_report_and_a_foreign_project_cannot_read_it() -> Result<()>
{
    verify_team_resume(false).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn team_revocation_after_resume_claim_blocks_the_model_and_transcript() -> Result<()> {
    verify_team_resume(true).await
}

async fn verify_team_resume(revoke: bool) -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter("warn,zen_agent_app=debug")
        .try_init();
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("state.db");
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &path,
            ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?,
    );
    let (owner, token) = account(&store, "owner", OrgRole::Member).await?;
    let (foreign, foreign_token) = account(&store, "foreign", OrgRole::Member).await?;
    let (admin, _) = account(&store, "admin", OrgRole::Admin).await?;
    let project = ProjectId(Uuid::new_v4());
    let separate = ProjectId(Uuid::new_v4());
    for (project_id, actor) in [(project, &owner), (separate, &foreign)] {
        store
            .create_project(&TeamProject {
                project_id,
                name: project_id.0.to_string(),
                enabled: true,
            })
            .await?;
        store
            .set_project_member(&project_id, &actor.user_id(), ProjectRole::Developer)
            .await?;
    }
    store
        .set_user_quotas(
            &admin,
            &owner.user_id(),
            &TeamUserQuotaPatch {
                max_concurrent_sessions: Some(3),
                ..Default::default()
            },
            16,
        )
        .await?;
    let users = temporary.path().join("users");
    let containers = Arc::new(session_workspace::FakeContainer::default());
    let workspace = Arc::new(
        WorkspaceService::new(store.clone(), users.clone())?
            .with_session_containers(containers.clone()),
    );
    let project_workspace = workspace
        .create_owned_workspace(&owner, "Research", Some(&project))
        .await?;
    let session = workspace
        .create_session(&owner, Some(&project_workspace.workspace_id), None)
        .await?;
    workspace
        .prepare_session(&owner, &session.session_id, &[])
        .await?;
    let config = SubagentProfileConfig {
        enabled: true,
        research_enabled: true,
        ..Default::default()
    };
    let (http, web) = tavily_fixture()?;
    let policy = temporary.path().join("risk-policy.toml");
    std::fs::write(
        &policy,
        concat!(
            include_str!("../../../../packaging/policies/team-risk-policy.toml"),
            "\n[web_research]\nallow_grants = true\n"
        ),
    )?;
    let app = RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_team_risk_policy_path(policy)
        .with_database_url(format!("sqlite://{}", path.display()).replace('\\', "/"))
        .with_sqlite_runtime_state_store(store.as_ref().clone())
        .with_workspace_root(users.clone())
        .with_session_workspace(workspace)
        .with_subagents(config.clone())
        .with_web_retrieval_deps(web)
        .build_with_chat_model(ParallelResearchModel::new())
        .await?;
    let ingress =
        TeamIngress::authentication_only_with_origin(None, Some(ORIGIN), store.clone(), None)
            .await?
            .with_resources(
                store.clone(),
                Arc::new(SqliteAccessStore::connect(&temporary.path().join("access.db")).await?),
            )
            .with_workspace_files(store.clone(), users)?
            .with_session_containers(containers)?
            .with_governance_app(app.clone());
    ingress.set_data_ready(true);
    let api = router(ingress);
    let base = format!("/api/v1/sessions/{}", session.session_id.0);
    let events_url = format!("{base}/events");
    let denied = api
        .clone()
        .oneshot(request("GET", &events_url, &foreign_token, None)?)
        .await?;
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    let response = api
        .clone()
        .oneshot(request("GET", &events_url, &token, None)?)
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let mut events = response.into_body().into_data_stream();
    let submit =
        {
            let (api, token, path) = (api.clone(), token.clone(), format!("{base}/prompts"));
            tokio::spawn(async move {
                json_request(&api, "POST", &path, &token, Some(json!({
                "prompt_text":"Research a public question.", "subagent_preset":"web_research"
            }))).await
            })
        };
    for _ in 0..2 {
        let plan = next_event(&mut events, "subagent.spawn.requested", None).await?;
        let plan_id = plan["plan_id"].as_str().context("missing plan ID")?;
        let review = format!("{base}/delegated-plans/{plan_id}/review");
        let body = json!({"decision":"approve","operator_reason":"Offline fixture approval"});
        let (status, _) =
            json_request(&api, "POST", &review, &foreign_token, Some(body.clone())).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, reviewed) = json_request(&api, "POST", &review, &token, Some(body)).await?;
        assert_eq!(status, StatusCode::OK, "{reviewed}");
    }
    let (status, initial) = tokio::time::timeout(Duration::from_secs(10), submit).await???;
    assert_eq!(status, StatusCode::OK, "{initial}");
    assert_eq!(initial["assistant_text"], WAITING);
    let stop = CancellationToken::new();
    let _guard = stop.clone().drop_guard();
    let worker = Uuid::new_v4();
    let mut children = tokio::task::JoinSet::new();
    for _ in 0..2 {
        let lease = store
            .claim_child(ClaimChild {
                worker,
                now: OffsetDateTime::now_utc(),
                max_running: 2,
                lease_secs: 30,
            })
            .await?
            .context("missing approved child")?;
        let (app, store, config, stop) = (app.clone(), store.clone(), config.clone(), stop.clone());
        children.spawn(async move {
            app.execute_delegated_child(&*store, lease, &config, stop)
                .await
        });
    }
    for _ in 0..2 {
        let state = tokio::time::timeout(Duration::from_secs(10), children.join_next())
            .await?
            .context("missing child outcome")???;
        assert_eq!(state, SubagentState::Completed);
    }
    let now = OffsetDateTime::now_utc();
    store.reconcile_children(now, true, true, false).await?;
    let lease = store
        .claim_research_resume(ClaimResearchResume {
            now,
            worker,
            lease_secs: 30,
        })
        .await?
        .context("missing Team resume")?;
    if revoke {
        let task = lease.task_id.clone();
        store
            .apply_team_governance(
                &admin,
                &TeamGovernanceChange::ProjectMember {
                    project_id: project,
                    user_id: owner.user_id(),
                    role: None,
                },
            )
            .await?;
        assert!(app
            .execute_research_resume(lease, stop.clone())
            .await
            .is_err());
        assert!(store
            .list_task_events(&task)
            .await?
            .iter()
            .all(|event| event.event_kind
                != zen_agent_domain::TaskEventKind::SubagentDispatchCommitted));
        assert_eq!(http.request_count(), 4);
        let (status, _) = json_request(&api, "GET", &base, &token, None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        return Ok(());
    }
    let result = app.execute_research_resume(lease, stop.clone()).await?;
    let final_event = next_event(
        &mut events,
        "AssistantTurnCompleted",
        initial["task_id"].as_str(),
    )
    .await?;
    assert_eq!(final_event["task_id"], result.task_id);
    assert_eq!(final_event["assistant_text"], result.assistant_text);
    assert!(result.assistant_text.contains(QUOTE));
    assert_eq!(http.request_count(), 4);
    let (status, body) = json_request(&api, "GET", &base, &token, None).await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains(QUOTE));
    let (status, _) = json_request(&api, "GET", &base, &foreign_token, None).await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    Ok(())
}
