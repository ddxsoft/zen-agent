#![cfg(all(feature = "edition-personal", feature = "edition-team"))]

use anyhow::{Context, Result};
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::{Connection, SqliteConnection};
use std::{path::Path, sync::Arc};
use tower::ServiceExt;
use uuid::Uuid;
use zen_agent_adapters::{
    migrate_approval_authority_v0200, SqliteRuntimeStateStore, TavilyWebRetrieval,
    ValidatedWebConfig,
};
use zen_agent_app::{
    team_auth::TeamAuthService, workspace::WorkspaceService, RuntimeBuilder,
    RuntimeWebRetrievalDeps,
};
use zen_agent_core::SubagentProfileConfig;
use zen_agent_domain::{
    ActorContext, ApprovalTtlPolicy, ChatCompletionOutcome, ChatCompletionRequest,
    ChatCompletionResult, ExecutionOrigin, ModelMessage, ModelMessageRole, OrgRole, ProjectId,
    ProjectRole, TeamProject, TeamUser, UserId, Workspace, WorkspaceId,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelPort, ModelAttemptContext, TeamGovernanceChange,
    TeamIdentityStorePort, WorkspaceStorePort,
};
use zen_agent_proto::control::{session_control_client::SessionControlClient, SubmitPromptRequest};
use zen_agent_service::{
    config::resolve_service_config,
    team_auth::{router, TeamIngress},
};

#[path = "../../../crates/zen-agent-app/tests/support/session_workspace.rs"]
#[allow(dead_code)]
mod session_workspace;
#[path = "support/v0221_retrieval.rs"]
mod support;

use support::{http::TavilyFixture, product_server::OwnedProductService, runtime::RuntimePool};

const ORIGIN: &str = "https://zen.internal.example.com";
const GAP: &str = "No verified source was requested.";

#[derive(Clone)]
struct ParentModel;

#[async_trait::async_trait]
impl ChatModelPort for ParentModel {
    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    fn max_context_units(&self) -> Option<u32> {
        Some(131_072)
    }

    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        anyhow::ensure!(
            request
                .tools
                .iter()
                .all(|tool| !tool.name.starts_with("native.agent.")),
            "unauthorized delegation tools"
        );
        Ok(final_text("ordinary reply"))
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _: &ModelAttemptContext,
        _: u32,
    ) -> Result<ChatCompletionWithUsage> {
        if !request.messages.iter().any(|message| {
            message.role == ModelMessageRole::System
                && message.content.starts_with("Parallel research:")
        }) {
            return Ok(ChatCompletionWithUsage {
                completion: self.complete(request).await?,
                usage: None,
            });
        }
        let mut tools: Vec<_> = request
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect();
        tools.sort_unstable();
        anyhow::ensure!(
            tools
                == [
                    "native.agent.cancel",
                    "native.agent.list",
                    "native.agent.result",
                    "native.agent.spawn",
                    "native.agent.wait",
                    "native.web.fetch",
                    "native.web.search",
                ],
            "unexpected parallel parent tools: {tools:?}"
        );
        Ok(ChatCompletionWithUsage {
            completion: final_text(&json!({"claims":[],"conflicts":[],"gaps":[GAP]}).to_string()),
            usage: None,
        })
    }
}

fn final_text(text: &str) -> ChatCompletionResult {
    ChatCompletionResult {
        outcome: ChatCompletionOutcome::FinalAssistantMessage {
            assistant_message: ModelMessage::assistant(text),
        },
    }
}

fn database_url(path: &Path) -> String {
    format!("sqlite://{}", path.display()).replace(std::path::MAIN_SEPARATOR, "/")
}

fn web_fixture(http: &TavilyFixture, stable: bool) -> Result<RuntimeWebRetrievalDeps> {
    let pool = RuntimePool::ready();
    let mut profile = support::http::config(2_097_152).profile().clone();
    profile.research_workflow_enabled = true;
    let config = ValidatedWebConfig::try_from(&profile)?;
    let web = Arc::new(TavilyWebRetrieval::new_for_fixture(
        config.clone(),
        pool.clone(),
        &http.endpoint(),
    )?);
    let deps = RuntimeWebRetrievalDeps::new(config, web, pool);
    Ok(if stable {
        deps.with_immutable_research_fixture()
    } else {
        deps
    })
}

async fn root_count(database: &str) -> Result<i64> {
    let mut db = SqliteConnection::connect(database)
        .await
        .with_context(|| format!("read delegation roots from {database}"))?;
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM delegation_roots")
        .fetch_one(&mut db)
        .await?)
}

#[tokio::test]
async fn personal_loopback_requires_an_explicit_qualified_opt_in() -> Result<()> {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let web = TavilyFixture::start(vec![])?;
    for (enabled, stable, expected) in [
        (false, Some(true), Some("subagent.disabled")),
        (true, None, Some("web.setup_needed")),
        (
            true,
            Some(false),
            Some("web.provider_qualification_required"),
        ),
        (true, Some(true), None),
    ] {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("state.db");
        let database = database_url(&path);
        let migrated = migrate_approval_authority_v0200(&path).await?;
        let state_db = database_url(&migrated.database_path);
        let profile = zen_agent_core::initialize_workspace_local_profile(tmp.path())?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let mut config = resolve_service_config(
            Some(listener.local_addr()?),
            Some(database.clone()),
            Some(profile.profile_dir),
        )?;
        config.workspace_root = tmp.path().to_path_buf();
        config.sandbox = None;
        config.approval = None;
        config.subagents.enabled = true;
        config.subagents.research_enabled = enabled;
        let product = OwnedProductService::start(
            &config,
            listener,
            stable.map(|stable| web_fixture(&web, stable)).transpose()?,
            Arc::new(ParentModel),
        )
        .await?;
        let mut client = SessionControlClient::connect(product.endpoint.clone()).await?;
        let initial = SubmitPromptRequest {
            session_id: product.session.clone(),
            prompt_text: "Research a public question.".into(),
            ..Default::default()
        };
        let mut ordinary = tonic::Request::new(initial.clone());
        ordinary
            .metadata_mut()
            .insert("subagent-preset", "web_research".parse()?);
        assert_eq!(
            client
                .submit_prompt(ordinary)
                .await?
                .into_inner()
                .assistant_text,
            "ordinary reply"
        );
        let invalid = client
            .submit_prompt(SubmitPromptRequest {
                subagent_preset: Some("unsupported".into()),
                ..initial.clone()
            })
            .await
            .expect_err("invalid preset");
        assert_eq!(invalid.code(), tonic::Code::InvalidArgument);
        assert_eq!(root_count(&state_db).await?, 0);

        let result = client
            .submit_prompt(SubmitPromptRequest {
                subagent_preset: Some("web_research".into()),
                ..initial
            })
            .await;
        if let Some(reason) = expected {
            let denied = result.expect_err("unqualified parallel research");
            assert_eq!(denied.code(), tonic::Code::FailedPrecondition);
            assert_eq!(denied.message(), reason);
            assert_eq!(root_count(&state_db).await?, 0);
        } else {
            let reply = result?.into_inner();
            assert!(
                reply.assistant_text.contains(GAP),
                "unexpected report {reply:?}"
            );
            assert_eq!(root_count(&state_db).await?, 1);
        }
        product.stop().await?;
    }
    assert_eq!(web.request_count(), 0);
    Ok(())
}

async fn team_token(
    store: &Arc<SqliteRuntimeStateStore>,
    name: &str,
) -> Result<(TeamUser, String)> {
    let account = store
        .create_user(&TeamUser {
            user_id: UserId(Uuid::new_v4()),
            display_name: name.into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;
    let pair = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let pairing = pair
        .issue_pairing_code(account.user_id, None, Some("cli"), name, Some(300))
        .await?;
    let token = pair
        .redeem_pairing_code(&pairing.pairing_code, "cli", name)
        .await?
        .token;
    Ok((account, token))
}

async fn submit_team(
    api: &Router,
    path: &str,
    token: &str,
    preset: Option<&str>,
) -> Result<(StatusCode, Value)> {
    let response = api
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(path)
                .header("host", ORIGIN.trim_start_matches("https://"))
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "prompt_text": "Research a public question.", "subagent_preset": preset
                    })
                    .to_string(),
                ))?,
        )
        .await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    Ok((
        status,
        serde_json::from_slice(&body).context("Team response JSON")?,
    ))
}

#[tokio::test]
async fn team_only_allows_the_authenticated_session_owner_to_open_a_root() -> Result<()> {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("state.db");
    let database = database_url(&path);
    let migrated = migrate_approval_authority_v0200(&path).await?;
    let state_db = database_url(&migrated.database_path);
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &path,
            ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?,
    );
    let (owner, token) = team_token(&store, "owner").await?;
    let (other, other_token) = team_token(&store, "another project member").await?;
    let project_id = ProjectId(Uuid::new_v4());
    store
        .create_project(&TeamProject {
            project_id,
            name: "Research".into(),
            enabled: true,
        })
        .await?;
    for account in [&owner, &other] {
        store
            .set_project_member(&project_id, &account.user_id, ProjectRole::Developer)
            .await?;
    }
    let actor = ActorContext::from_verified(&owner, ExecutionOrigin::RemoteHttp);
    let workspace_id = WorkspaceId(Uuid::new_v4().to_string());
    store
        .create_workspace(&Workspace {
            workspace_id: workspace_id.clone(),
            owner_id: owner.user_id,
            project_id: Some(project_id),
            name: "Research workspace".into(),
            container_image: "default".into(),
            is_default: false,
            archived: false,
        })
        .await?;
    let users = tmp.path().join("users");
    let workspace = Arc::new(
        WorkspaceService::new(store.clone(), users.clone())?
            .with_session_containers(Arc::new(session_workspace::FakeContainer::default())),
    );
    let session = workspace
        .create_session(&actor, Some(&workspace_id), None)
        .await?;
    let submit = format!("/api/v1/sessions/{}/prompts", session.session_id.0);
    let web = TavilyFixture::start(vec![])?;
    for stable in [false, true] {
        let deps = web_fixture(&web, stable)?;
        let app = RuntimeBuilder::sqlite_defaults()
            .with_team_enforced(true)
            .with_team_risk_policy_path(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../packaging/policies/team-risk-policy.toml"),
            )
            .with_database_url(database.clone())
            .with_workspace_root(users.clone())
            .with_sqlite_runtime_state_store((*store).clone())
            .with_session_workspace(workspace.clone())
            .with_credential_pool(RuntimePool::ready())
            .with_web_retrieval_deps(deps)
            .with_subagents(SubagentProfileConfig {
                enabled: true,
                research_enabled: true,
                ..Default::default()
            })
            .build_with_chat_model(ParentModel)
            .await?;
        let ingress =
            TeamIngress::authentication_only_with_origin(None, Some(ORIGIN), store.clone(), None)
                .await?
                .with_governance_app(app);
        ingress.set_data_ready(true);
        let api = router(ingress);

        let (status, _) = submit_team(&api, &submit, &other_token, Some("web_research")).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = submit_team(&api, &submit, &token, Some("unsupported")).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, ordinary) = submit_team(&api, &submit, &token, None).await?;
        assert!(status.is_success(), "{status} {ordinary}");
        assert_eq!(ordinary["assistant_text"], "ordinary reply");
        assert_eq!(root_count(&state_db).await?, 0);

        let (status, reply) = submit_team(&api, &submit, &token, Some("web_research")).await?;
        if stable {
            assert!(status.is_success(), "{status} {reply}");
            assert!(
                reply["assistant_text"]
                    .as_str()
                    .is_some_and(|text| text.contains(GAP)),
                "{reply}"
            );
            assert_eq!(root_count(&state_db).await?, 1);
            let admin = store
                .create_user(&TeamUser {
                    user_id: UserId(Uuid::new_v4()),
                    display_name: "Administrator".into(),
                    org_role: OrgRole::Admin,
                    enabled: true,
                })
                .await?;
            store
                .apply_team_governance(
                    &ActorContext::from_verified(&admin, ExecutionOrigin::RemoteHttp),
                    &TeamGovernanceChange::ProjectMember {
                        project_id,
                        user_id: owner.user_id,
                        role: None,
                    },
                )
                .await?;
            let (status, denied) = submit_team(&api, &submit, &token, Some("web_research")).await?;
            assert_eq!(status, StatusCode::NOT_FOUND, "{denied}");
            assert_eq!(root_count(&state_db).await?, 1);
        } else {
            assert_eq!(status, StatusCode::CONFLICT, "{reply}");
            assert_eq!(reply["error"], "web.provider_qualification_required");
            assert_eq!(root_count(&state_db).await?, 0);
        }
    }
    assert_eq!(web.request_count(), 0);
    Ok(())
}
