#![cfg(all(feature = "edition-personal", feature = "edition-team"))]

use anyhow::{Context, Result};
use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    http::{Request, Response, StatusCode},
    Router,
};
use serde_json::{json, Value};
use std::{fs, sync::Arc, time::Duration};
use tower::ServiceExt;
use uuid::Uuid;
use zen_agent_adapters::{
    FilesystemSkillCatalog, SqliteRuntimeStateStore, TavilyWebRetrieval, ValidatedWebConfig,
};
use zen_agent_app::{
    team_auth::TeamAuthService, workspace::WorkspaceService, RuntimeBuilder,
    RuntimeWebRetrievalDeps,
};
use zen_agent_domain::*;
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelPort, ModelAttemptContext, TeamIdentityStorePort,
    WorkspaceStorePort,
};
use zen_agent_service::team_auth::{router, TeamIngress};

#[path = "../../../crates/zen-agent-app/tests/support/session_workspace.rs"]
#[allow(dead_code)]
mod session_workspace;
#[path = "support/v0221_retrieval.rs"]
mod support;
use support::http::{FixtureResponse, TavilyFixture};

const ORIGIN: &str = "https://zen.internal.example.com";
const REPLAY_FOREIGN_DRAFT: &str = "Fixture foreign draft: ";

#[derive(Clone)]
struct ProductResearchModel;

#[async_trait]
impl ChatModelPort for ProductResearchModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        if let Some(draft) = request.messages.iter().find_map(|message| {
            (message.role == ModelMessageRole::User)
                .then(|| message.content.strip_prefix(REPLAY_FOREIGN_DRAFT))
                .flatten()
        }) {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(draft.to_owned()),
                },
            });
        }
        let outputs: Vec<Value> = request
            .messages
            .iter()
            .rev()
            .take_while(|message| message.role != ModelMessageRole::User)
            .filter(|message| message.role == ModelMessageRole::Tool)
            .filter_map(|message| serde_json::from_str(&message.content).ok())
            .collect();
        let call = |name: &str, arguments: Value| ChatCompletionOutcome::ToolCalls {
            tool_calls: vec![ModelToolCall {
                tool_call_id: Uuid::new_v4().to_string(),
                tool_name: name.into(),
                arguments_json: arguments.to_string(),
            }],
        };
        let outcome = match outputs.first() {
            None => {
                anyhow::ensure!(request
                    .tools
                    .iter()
                    .any(|tool| tool.name == "native.web.search"));
                call(
                    "native.web.search",
                    json!({"queries":["Node.js 22 LTS", "Node.js 22 end of life"]}),
                )
            }
            Some(search) if search["results"].is_array() => {
                let url = search["results"][0]["url"]
                    .as_str()
                    .context("missing search result")?;
                call(
                    "native.web.fetch",
                    json!({
                        "urls":[url], "focus":{"query":"Extract LTS and end-of-life dates."}
                    }),
                )
            }
            Some(extract) => {
                let page = &extract["pages"][0];
                let id = page["evidence_id"]
                    .as_str()
                    .context("missing same-task evidence")?;
                let passage = page["content"]
                    .as_str()
                    .context("missing focused extract")?;
                let draft = json!({
                    "claims":[{"claim_id":"lts","text":passage,"citations":[{
                        "evidence_id":id, "start_byte":0, "end_byte":passage.len(), "quote":passage
                    }]}],"conflicts":[],"gaps":[]
                });
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(draft.to_string()),
                }
            }
        };
        Ok(ChatCompletionResult { outcome })
    }

    fn max_context_units(&self) -> Option<u32> {
        Some(131_072)
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> Result<ChatCompletionWithUsage> {
        assert!(max_output_tokens > 0);
        Ok(ChatCompletionWithUsage {
            completion: self.complete(request).await?,
            usage: None,
        })
    }
}

async fn http(
    router: &Router,
    method: &str,
    path: &str,
    token: &str,
    data: Value,
) -> Result<Response<Body>> {
    Ok(router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("host", ORIGIN.trim_start_matches("https://"))
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(data.to_string()))?,
        )
        .await?)
}

async fn json_body(response: Response<Body>) -> Result<Value> {
    let status = response.status();
    let body = to_bytes(response.into_body(), 256 * 1024).await?;
    anyhow::ensure!(
        status.is_success(),
        "{status}: {}",
        String::from_utf8_lossy(&body)
    );
    Ok(serde_json::from_slice(&body)?)
}

async fn approve_updates(
    router: &Router,
    session: &str,
    request: &str,
    token: &str,
) -> Result<Value> {
    json_body(
        http(
            router,
            "POST",
            &format!("{session}/approvals/{request}/decide"),
            token,
            json!({"decision":"approve", "scope":"once"}),
        )
        .await?,
    )
    .await
}

async fn project_session(
    store: &SqliteRuntimeStateStore,
    workspace: &WorkspaceService,
    actor: &ActorContext,
    project_id: ProjectId,
) -> Result<SessionRecord> {
    store
        .set_project_member(&project_id, &actor.user_id(), ProjectRole::Developer)
        .await?;
    let workspace_id = WorkspaceId(Uuid::new_v4().to_string());
    store
        .create_workspace(&Workspace {
            workspace_id: workspace_id.clone(),
            owner_id: actor.user_id(),
            project_id: Some(project_id),
            name: "Research workspace".into(),
            container_image: "default".into(),
            is_default: false,
            archived: false,
        })
        .await?;
    workspace
        .create_session(actor, Some(&workspace_id), None)
        .await
}

#[tokio::test]
async fn team_research_uses_scoped_approvals_and_publishes_to_owner_transcript_and_sse(
) -> Result<()> {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let case_list: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/v0272_research/dev.json"))?;
    let case = case_list
        .iter()
        .find(|case| case["id"] == "ZH01")
        .context("ZH01 fixture")?;
    let source = &case["sources"][0];
    let question = case["question"].as_str().context("fixture question")?;
    let url = source["url"].as_str().context("fixture URL")?;
    let passage = source["passage"].as_str().context("fixture passage")?;
    let search = json!({"results":[{"url":url,"title":"Node.js","content":"Source metadata"}],"usage":{"credits":1}});
    let provider = TavilyFixture::start(vec![
        FixtureResponse::json(search.clone()),
        FixtureResponse::json(search),
        FixtureResponse::json(
            json!({"results":[{"url":url,"raw_content":passage}],"failed_results":[],"usage":{"credits":1}}),
        ),
    ])?;
    let root = tempfile::tempdir()?;
    let skills = root.path().join("skills/web-research");
    fs::create_dir_all(&skills)?;
    fs::write(
        skills.join("SKILL.md"),
        include_str!("../../../examples/skills/web-research/SKILL.md"),
    )?;
    let database = root.path().join("state.db");
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &database,
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let pair = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let mut accounts = Vec::new();
    for name in ["owner", "other"] {
        let account = store
            .create_user(&TeamUser {
                user_id: UserId(Uuid::new_v4()),
                display_name: name.into(),
                org_role: OrgRole::Member,
                enabled: true,
            })
            .await?;
        let pairing = pair
            .issue_pairing_code(account.user_id.clone(), None, Some("cli"), name, Some(300))
            .await?;
        let token = pair
            .redeem_pairing_code(&pairing.pairing_code, "cli", name)
            .await?
            .token;
        accounts.push((account, token));
    }
    let (owner, token) = &accounts[0];
    let (other, other_token) = &accounts[1];
    let actor = ActorContext::from_verified(owner, ExecutionOrigin::RemoteHttp);
    let users = root.path().join("users");
    let workspace = Arc::new(
        WorkspaceService::new(store.clone(), users.clone())?
            .with_session_containers(Arc::new(session_workspace::FakeContainer::default())),
    );
    let project = TeamProject {
        project_id: ProjectId(Uuid::new_v4()),
        name: "Research project".into(),
        enabled: true,
    };
    store.create_project(&project).await?;
    let session = project_session(&store, &workspace, &actor, project.project_id).await?;
    let other_actor = ActorContext::from_verified(other, ExecutionOrigin::RemoteHttp);
    let other_session =
        project_session(&store, &workspace, &other_actor, project.project_id).await?;
    let session_path = format!("/api/v1/sessions/{}", session.session_id.0);
    let pool = support::runtime::RuntimePool::ready();
    let mut profile = support::http::config(2097152).profile().clone();
    profile.research_workflow_enabled = true;
    let config = ValidatedWebConfig::try_from(&profile)?;
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        config.clone(),
        pool.clone(),
        &provider.endpoint(),
    )?);
    let app = RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_team_risk_policy_path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/policies/team-risk-policy.toml"),
        )
        .with_database_url(format!("sqlite://{}", database.display()).replace('\\', "/"))
        .with_workspace_root(users)
        .with_sqlite_runtime_state_store((*store).clone())
        .with_session_workspace(workspace)
        .with_credential_pool(pool.clone())
        .with_web_retrieval_deps(RuntimeWebRetrievalDeps::new(config, port, pool))
        .build_with_chat_model_and_extension_catalog(
            ProductResearchModel,
            FilesystemSkillCatalog::new(root.path().join("profile"), root.path().join("skills")),
        )
        .await?;
    let ingress = TeamIngress::authentication_only_with_origin(None, Some(ORIGIN), store, None)
        .await?
        .with_governance_app(app.clone());
    ingress.set_data_ready(true);
    let api = router(ingress);
    let submit_path = format!("{session_path}/prompts");
    let request_body = json!({"prompt_text":question,"skill_names":["web-research"]});
    assert_eq!(
        http(
            &api,
            "POST",
            &submit_path,
            other_token,
            request_body.clone()
        )
        .await?
        .status(),
        StatusCode::NOT_FOUND,
    );
    let first = json_body(http(&api, "POST", &submit_path, token, request_body.clone()).await?)
        .await
        .context("submit Team research prompt")?;
    assert_eq!(first["task_lifecycle_state"], "WAITING_APPROVAL");
    assert_eq!(provider.request_count(), 0);
    let search_id = first["approval_request_id"]
        .as_str()
        .context("search approval")?;
    let approved = approve_updates(&api, &session_path, search_id, token)
        .await
        .context("approve Team research search")?;
    assert_eq!(approved["task_lifecycle_state"], "WAITING_APPROVAL");
    assert_eq!(provider.request_count(), 2);

    let task_id = first["task_id"].as_str().context("submitted task ID")?;
    let events = app
        .session()
        .list_runtime_events_after(session.session_id.0.to_string(), 0)
        .await?;
    let extract_id = events
        .iter()
        .filter(|event| event.event_kind == "ApprovalRequired")
        .filter_map(|event| {
            serde_json::from_str::<ApprovalRequiredPayload>(&event.payload_json).ok()
        })
        .find(|event| event.task_id == task_id && event.approval_request_id != search_id)
        .context("extract needs its own approval")?
        .approval_request_id;
    let completed = approve_updates(&api, &session_path, &extract_id, token)
        .await
        .context("approve Team research extract")?;
    assert_eq!(completed["task_lifecycle_state"], "COMPLETED");
    assert_eq!(provider.request_count(), 3);
    let outputs: Vec<Value> = app
        .task()
        .list_task_tool_calls(task_id.to_owned())
        .await?
        .into_iter()
        .filter_map(|record| serde_json::from_str::<Value>(record.output_json.as_deref()?).ok())
        .collect();
    let credits: u64 = outputs
        .iter()
        .filter_map(|output| output["usage"]["budget_charged_credits"].as_u64())
        .sum();
    assert_eq!(credits, 3);

    assert_eq!(
        http(&api, "GET", &session_path, other_token, Value::Null)
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    let transcript = json_body(http(&api, "GET", &session_path, token, Value::Null).await?).await?;
    assert!(transcript.to_string().contains("SHA-256"));
    assert!(transcript.to_string().contains(url));

    let sse_path = format!("{session_path}/events");
    assert_eq!(
        http(&api, "GET", &sse_path, other_token, Value::Null)
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    let sse = http(&api, "GET", &sse_path, token, Value::Null).await?;
    assert_eq!(sse.status(), StatusCode::OK);
    assert_eq!(sse.headers()["content-type"], "text/event-stream");
    let mut frames = sse.into_body().into_data_stream();
    use tokio_stream::StreamExt;
    let received = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = frames.next().await {
            let frame = frame?;
            let text = String::from_utf8_lossy(&frame);
            if text.contains("AssistantTurnCompleted") && text.contains("SHA-256") {
                return Ok::<_, anyhow::Error>(true);
            }
        }
        Ok(false)
    })
    .await??;
    assert!(received, "owner SSE must include the verified report");

    let waiting = json_body(http(&api, "POST", &submit_path, token, request_body).await?).await?;
    assert_eq!(waiting["task_lifecycle_state"], "WAITING_APPROVAL");
    let canceled_approval = waiting["approval_request_id"]
        .as_str()
        .context("new approval")?;
    let cancel_path = format!("{session_path}/cancel");
    let cancelled = json_body(http(&api, "POST", &cancel_path, token, Value::Null).await?).await?;
    assert_eq!(cancelled["cancelled"], true);
    assert!(
        approve_updates(&api, &session_path, canceled_approval, token)
            .await
            .is_err()
    );
    assert_eq!(provider.request_count(), 3, "late approval cannot dispatch");

    let page = outputs
        .iter()
        .find_map(|output| output["pages"].get(0))
        .context("owner's extracted evidence")?;
    let quote = page["content"].as_str().context("owner's passage")?;
    let foreign_draft = json!({
        "claims":[{"claim_id":"foreign","text":"Foreign evidence claim", "citations":[{
            "evidence_id":page["evidence_id"], "start_byte":0, "end_byte":quote.len(), "quote":quote
        }]}],"conflicts":[],"gaps":[]
    });
    let foreign_session_id = other_session.session_id.0.to_string();
    let foreign_submit_path = format!("/api/v1/sessions/{foreign_session_id}/prompts");
    let result = http(&api, "POST", &foreign_submit_path, other_token, json!({
        "prompt_text":format!("{REPLAY_FOREIGN_DRAFT}{foreign_draft}"), "skill_names":["web-research"]
    })).await?;
    assert_eq!(result.status(), StatusCode::SERVICE_UNAVAILABLE);
    let foreign_events = app
        .session()
        .list_runtime_events_after(foreign_session_id, 0)
        .await?;
    assert!(foreign_events.iter().any(|event| {
        event.event_kind == "TaskStateChanged"
            && event.payload_json.contains("research.citation_invalid")
    }));
    assert!(foreign_events.iter().all(|event| {
        !matches!(
            event.event_kind.as_str(),
            "AssistantDelta" | "AssistantTurnCompleted"
        )
    }));
    assert_eq!(provider.request_count(), 3);
    Ok(())
}
