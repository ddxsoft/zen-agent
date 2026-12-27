use anyhow::{Context, Result};
use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    Router,
};
use http::{Request, StatusCode};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt;
use zen_agent_adapters::{mobile_access::sqlite::SqliteAccessStore, SqliteRuntimeStateStore};
use zen_agent_app::{
    team_auth::{LoginPoll, TeamAuthService},
    workspace::WorkspaceService,
};
use zen_agent_domain::{
    mobile_access::{ArtifactRef, FrozenOutputContext, OutputClaim, OutputCommand, OwnerKey},
    ActorContext, ApprovalPresentationV1, ApprovalRequestLifecycle, ApprovalScope,
    ApprovalTtlPolicy, ApproverRoute, AssistantTurnCompletedPayload, BackendKind,
    ExecutionIdentity, ExecutionOrigin, ExternalIdentity, OrgRole, PolicyDecision,
    PolicyDecisionOutcome, PolicyToolReplayInput, ProjectId, ProjectRole,
    RiskClass, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SecurityDigest, TaskId, TaskLifecycleState, TaskRecord,
    TeamUser, ToolApprovalMode, ToolRiskClass, UserId, UserPromptSubmittedPayload,
    DEFAULT_APPROVAL_REQUEST_TTL_SECONDS, MAX_EXACT_RULE_GRANT_TTL_SECONDS,
    MAX_SESSION_GRANT_TTL_SECONDS, POLICY_TOOL_ONCE_REASON_CODE,
};
use zen_agent_ports::{
    mobile_access::AccessStorePort, mobile_outputs::OutputStorePort, ApprovalAuthorityStorePort,
    IdentityProviderPort, RuntimeEventStorePort, TaskStorePort, TeamIdentityStorePort,
};

#[path = "../../../crates/zen-agent-app/tests/support/session_workspace.rs"]
#[allow(dead_code)]
mod session_workspace;

struct Provider;
#[async_trait]
impl IdentityProviderPort for Provider {
    fn authorization_url(&self, state: &str) -> Result<String> {
        Ok(format!("https://feishu.example/auth?state={state}"))
    }
    async fn exchange_code(&self, code: &str) -> Result<zen_agent_domain::ExternalIdentity> {
        ExternalIdentity::feishu("app", "tenant", code)
    }
}

async fn login_user(
    auth: &TeamAuthService,
    store: &SqliteRuntimeStateStore,
    name: &str,
    org_role: OrgRole,
) -> Result<(TeamUser, ActorContext, String)> {
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: name.into(),
        org_role,
        enabled: true,
    };
    store.create_user(&user).await?;
    let identity = ExternalIdentity::feishu("app", "tenant", name)?;
    store
        .link_identity(
            &user.user_id,
            identity.provider(),
            identity.external_user_id(),
        )
        .await?;
    let start = auth.start("web", name).await?;
    let browser = auth.browser_binding()?;
    let url = auth
        .begin_oauth(&start.user_code, &browser.csrf, &browser.cookie)
        .await?;
    auth.callback(url.split("state=").nth(1).unwrap(), &browser.cookie, name)
        .await?;
    let LoginPoll::Token { token, .. } = auth.poll(&start.device_secret).await? else {
        panic!("expected token")
    };
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
    Ok((user, actor, token))
}

async fn http_call(
    app: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<serde_json::Value>,
) -> http::Response<Body> {
    let bytes = body
        .map(|v| v.to_string().into_bytes())
        .unwrap_or_default();
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "zen.example")
        .header("content-length", bytes.len());
    if !bytes.is_empty() {
        req = req.header("content-type", "application/json");
    }
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    app.clone()
        .oneshot(req.body(Body::from(bytes)).unwrap())
        .await
        .unwrap()
}

async fn json_body(response: http::Response<Body>) -> Result<serde_json::Value> {
    Ok(serde_json::from_slice(
        &to_bytes(response.into_body(), 1024 * 1024).await?,
    )?)
}

fn digest(label: &str) -> SecurityDigest {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(label.as_bytes());
    let mut hex = String::with_capacity(64);
    for b in hash {
        hex.push_str(&format!("{b:02x}"));
    }
    SecurityDigest::parse(format!("sha256:{hex}")).expect("valid digest")
}

#[tokio::test]
async fn team_sessions_maximum_page_keeps_cursor_until_the_last_session() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let ttl = ApprovalTtlPolicy::new(
        DEFAULT_APPROVAL_REQUEST_TTL_SECONDS,
        MAX_SESSION_GRANT_TTL_SECONDS,
        MAX_EXACT_RULE_GRANT_TTL_SECONDS,
    )?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(&temp.path().join("state.db"), ttl)
            .await?,
    );
    let auth = Arc::new(
        TeamAuthService::new(store.clone(), store.clone(), Some(Arc::new(Provider))).await?,
    );
    let (_, actor, token) = login_user(&auth, &store, "Alice", OrgRole::Member).await?;
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let workspace = service.ensure_default(&actor).await?;
    let mut expected = BTreeSet::new();
    for _ in 0..100 {
        let session = service
            .create_session(&actor, Some(&workspace.workspace_id), None)
            .await?;
        expected.insert(session.session_id.0.to_string());
    }
    let app = zen_agent_service::team_auth::router(
        zen_agent_service::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
            .with_workspace_files(store, temp.path().join("users"))?,
    );
    let path = format!(
        "/api/v1/sessions?workspace_id={}&limit=100",
        workspace.workspace_id.0
    );
    let full_last_page = json_body(http_call(&app, "GET", &path, Some(&token), None).await).await?;
    assert_eq!(full_last_page["items"].as_array().unwrap().len(), 100);
    assert!(full_last_page["next_cursor"].is_null(), "exactly 100 sessions is the final page");
    let extra = service
        .create_session(&actor, Some(&workspace.workspace_id), None)
        .await?;
    expected.insert(extra.session_id.0.to_string());
    let first = json_body(http_call(&app, "GET", &path, Some(&token), None).await).await?;
    assert_eq!(first["items"].as_array().unwrap().len(), 100);
    let cursor = first["next_cursor"]
        .as_str()
        .expect("a full maximum-size page must retain a cursor when another session exists");
    let last = json_body(
        http_call(&app, "GET", &format!("{path}&cursor={cursor}"), Some(&token), None).await,
    )
    .await?;
    assert_eq!(last["items"].as_array().unwrap().len(), 1);
    assert!(last["next_cursor"].is_null());
    let actual: BTreeSet<_> = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(last["items"].as_array().unwrap())
        .map(|item| item["session_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(actual, expected, "pagination must not skip or duplicate sessions");
    Ok(())
}

#[tokio::test]
async fn team_sessions_overview_and_pending_approvals_enforce_ownership_and_maintainer_scope()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let db_path = temp.path().join("state.db");
    let ttl_policy = ApprovalTtlPolicy::new(
        DEFAULT_APPROVAL_REQUEST_TTL_SECONDS,
        MAX_SESSION_GRANT_TTL_SECONDS,
        MAX_EXACT_RULE_GRANT_TTL_SECONDS,
    )?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl_policy.clone()).await?,
    );
    let authority = store.v0200_approval_authority_store(ttl_policy).await?;
    let auth = Arc::new(
        TeamAuthService::new(store.clone(), store.clone(), Some(Arc::new(Provider))).await?,
    );
    let containers = Arc::new(session_workspace::FakeContainer::default());
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(containers.clone());

    let (user_a, actor_a, token_a) = login_user(&auth, &store, "Alice", OrgRole::Member).await?;
    let (_user_b, _actor_b, token_b) = login_user(&auth, &store, "Bob", OrgRole::Member).await?;
    let (admin_m, admin_actor, token_m) =
        login_user(&auth, &store, "MaintainerAdmin", OrgRole::Admin).await?;

    let project_id = ProjectId(uuid::Uuid::new_v4());
    store
        .apply_team_governance(
            &admin_actor,
            &zen_agent_ports::TeamGovernanceChange::CreateProject {
                project_id,
                name: "Core".into(),
            },
        )
        .await?;
    store
        .apply_team_governance(
            &admin_actor,
            &zen_agent_ports::TeamGovernanceChange::ProjectMember {
                project_id,
                user_id: user_a.user_id,
                role: Some(ProjectRole::Developer),
            },
        )
        .await?;
    store
        .apply_team_governance(
            &admin_actor,
            &zen_agent_ports::TeamGovernanceChange::ProjectMember {
                project_id,
                user_id: admin_m.user_id,
                role: Some(ProjectRole::Maintainer),
            },
        )
        .await?;

    let ws_private = service.ensure_default(&actor_a).await?;
    let ws_project = service
        .create_owned_workspace(&actor_a, "Project WS", Some(&project_id))
        .await?;

    let s1 = service
        .create_session(&actor_a, Some(&ws_private.workspace_id), None)
        .await?;
    let s2 = service
        .create_session(&actor_a, Some(&ws_project.workspace_id), None)
        .await?;

    let now = OffsetDateTime::now_utc();
    // Append transcript events & task & artifact & self-approval to s1
    let task1_id = TaskId(uuid::Uuid::new_v4());
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(uuid::Uuid::new_v4()),
            session_id: s1.session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: "turn-1".into(),
                prompt_text: "Summarize monthly report".into(),
            })?,
            recorded_at: now,
        })
        .await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(uuid::Uuid::new_v4()),
            session_id: s1.session_id.clone(),
            sequence_no: 2,
            event_kind: RuntimeEventKind::AssistantTurnCompleted,
            payload_json: serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: task1_id.0.to_string(),
                turn_id: "turn-1".into(),
                assistant_text: "Report summary ready.".into(),
            })?,
            recorded_at: now + Duration::seconds(1),
        })
        .await?;
    let task1 = store
        .create_task(TaskRecord {
            task_id: task1_id,
            session_id: s1.session_id.clone(),
            turn_id: "turn-1".into(),
            workspace_id: ws_private.workspace_id.0.clone(),
            input_text: "Summarize monthly report".into(),
            lifecycle_state: TaskLifecycleState::WaitingApproval,
            created_at: now,
            updated_at: now,
        })
        .await?;
    service.prepare_session(&actor_a, &s1.session_id, &[]).await?;
    std::fs::write(
        s1.authorization_root.join("workspace/outputs/summary.txt"),
        b"artifact payload",
    )?;
    let artifact = service
        .deliver_artifact(&actor_a, &s1.session_id, "summary.txt")
        .await
        .context("exporting the overview fixture artifact")?;

    let exec_digest = digest("plan-self");
    let req_self = ScopedApprovalRequestRecord {
        request_id: ScopedApprovalRequestId::new(),
        requested_execution_id: ExecutionIdentity::new(),
        task_id: task1.task_id.clone(),
        session_id: s1.session_id.clone(),
        turn_id: "turn-1".into(),
        tool_call_id: "tc-1".into(),
        origin: ExecutionOrigin::RemoteHttp,
        operator_routing_identity: user_a.user_id.0.to_string(),
        approver_route: ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: "sandbox.process".into(),
        tool_descriptor_digest: digest("tool"),
        risk_classes: BTreeSet::from([RiskClass::ProcessExecute]),
        reason_codes: BTreeSet::from(["approval.required".into()]),
        summary: ApprovalPresentationV1::from_exact_binding(
            "sandbox.process",
            &exec_digest,
            None,
        )?,
        backend: BackendKind::Docker,
        execution_plan_digest: exec_digest,
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        trust_binding: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: BTreeSet::from([ApprovalScope::Once]),
        effective_scope: None,
        policy_revision: "rev-1".into(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at: now + Duration::minutes(10),
        decision_actor: None,
        decision_note: None,
        created_at: now,
        updated_at: now,
    };
    authority.create_scoped_request(req_self.clone()).await?;

    // ProjectMaintainer-routed approval on s2
    let task2 = store
        .create_task(TaskRecord {
            task_id: TaskId(uuid::Uuid::new_v4()),
            session_id: s2.session_id.clone(),
            turn_id: "turn-2".into(),
            workspace_id: ws_project.workspace_id.0.clone(),
            input_text: "Publish report".into(),
            lifecycle_state: TaskLifecycleState::WaitingApproval,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let maint_digest = digest("plan-maint");
    let maint_policy_rev = digest("policy-rev").as_str().to_owned();
    let req_maint = ScopedApprovalRequestRecord {
        request_id: ScopedApprovalRequestId::new(),
        requested_execution_id: ExecutionIdentity::new(),
        task_id: task2.task_id.clone(),
        session_id: s2.session_id.clone(),
        turn_id: "turn-2".into(),
        tool_call_id: "tc-2".into(),
        origin: ExecutionOrigin::RemoteHttp,
        operator_routing_identity: user_a.user_id.0.to_string(),
        approver_route: ApproverRoute::ProjectMaintainer,
        target_project_id: Some(project_id),
        tool_name: "workspace.publish_document".into(),
        tool_descriptor_digest: digest("tool-pub"),
        risk_classes: BTreeSet::from([RiskClass::Network]),
        reason_codes: BTreeSet::from([POLICY_TOOL_ONCE_REASON_CODE.into()]),
        summary: ApprovalPresentationV1::from_exact_binding(
            "workspace.publish_document",
            &maint_digest,
            None,
        )?,
        backend: BackendKind::BrokeredInProcess,
        execution_plan_digest: maint_digest,
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        trust_binding: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: BTreeSet::from([ApprovalScope::Once]),
        effective_scope: None,
        policy_revision: maint_policy_rev.clone(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at: now + Duration::minutes(10),
        decision_actor: None,
        decision_note: None,
        created_at: now,
        updated_at: now,
    };
    let maint_binding = PolicyToolReplayInput {
        workspace_id: ws_project.workspace_id.0.clone(),
        authorization_root: s2.authorization_root.clone(),
        working_directory: s2.working_directory.clone(),
        sandbox_profile_name: "default".into(),
        estimated_tool_units: 1,
        completion_mode: "tool_prompt".into(),
        input_json: serde_json::json!({
            "artifact_id": artifact.artifact_id,
            "project_id": project_id,
            "document_path": "reviewed/summary.txt",
        })
        .to_string(),
        provider_tool_call_id: Some("tc-2".into()),
        web_binding_json: None,
        mcp_binding_json: None,
        mcp_approval_binding_digest: None,
        mcp_grant_binding_digest: None,
        mcp_grant_expires_at: None,
        mcp_mutation_scope: None,
        mcp_network_scope: None,
        mcp_risk_class: None,
        policy_decision: Some(PolicyDecision {
            tool_name: "workspace.publish_document".into(),
            outcome: PolicyDecisionOutcome::RequireApproval,
            reason: "maintainer review".into(),
            sandbox_profile_name: "default".into(),
            estimated_tool_units: 1,
            risk_reason: None,
            approval_pattern_key: None,
            risk_class: Some(ToolRiskClass::SensitiveShared),
            approval_mode: Some(ToolApprovalMode::ApproveMaintainer),
            policy_revision: Some(maint_policy_rev),
        }),
        sealed_binding: Some(zen_agent_domain::SealedToolBinding::WorkspaceArtifact {
            owner_id: user_a.user_id.0.to_string(),
            session_id: s2.session_id.0.to_string(),
            task_id: task2.task_id.0.to_string(),
            tool: "workspace.publish_document".into(),
            artifact_id: artifact.artifact_id.clone(),
            sha256: artifact.sha256.clone(),
            size: artifact.size,
        }),
        continuation: None,
    };
    authority
        .create_policy_tool_request(req_maint.clone(), maint_binding)
        .await?;

    let app = zen_agent_service::team_auth::router(
        zen_agent_service::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
            .with_workspace_files(store.clone(), temp.path().join("users"))?
            .with_session_containers(containers)?,
    );

    // Unauthenticated fails 401
    for p in [
        "/api/v1/sessions".to_string(),
        format!("/api/v1/sessions/{}", s1.session_id.0),
        "/api/v1/approvals/pending".to_string(),
    ] {
        assert_eq!(http_call(&app, "GET", &p, None, None).await.status(), StatusCode::UNAUTHORIZED);
    }

    // Filtered list + pagination
    let all_a = http_call(&app, "GET", "/api/v1/sessions?limit=1", Some(&token_a), None).await;
    assert_eq!(all_a.status(), StatusCode::OK);
    let page1 = json_body(all_a).await?;
    assert_eq!(page1["items"].as_array().unwrap().len(), 1);
    let cursor = page1["next_cursor"].as_str().unwrap();
    let page2 = json_body(
        http_call(
            &app,
            "GET",
            &format!("/api/v1/sessions?limit=1&cursor={cursor}"),
            Some(&token_a),
            None,
        )
        .await,
    )
    .await?;
    assert_eq!(page2["items"].as_array().unwrap().len(), 1);
    assert!(page2["next_cursor"].is_null());

    let filtered = json_body(
        http_call(
            &app,
            "GET",
            &format!("/api/v1/sessions?workspace_id={}", ws_private.workspace_id.0),
            Some(&token_a),
            None,
        )
        .await,
    )
    .await?;
    assert_eq!(filtered["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        filtered["items"][0]["session_id"].as_str().unwrap(),
        s1.session_id.0.to_string()
    );
    assert_eq!(filtered["items"][0]["pending_approval_count"], 1);
    assert_eq!(
        filtered["items"][0]["latest_task_state"].as_str().unwrap(),
        "WAITING_APPROVAL"
    );

    // Detail aggregation for s1
    let detail_resp = http_call(
        &app,
        "GET",
        &format!("/api/v1/sessions/{}", s1.session_id.0),
        Some(&token_a),
        None,
    )
    .await;
    assert_eq!(detail_resp.status(), StatusCode::OK);
    let detail = json_body(detail_resp).await?;
    assert_eq!(detail["messages"].as_array().unwrap().len(), 2);
    assert_eq!(detail["messages"][0]["role"], "user");
    assert_eq!(detail["messages"][1]["role"], "assistant");
    assert_eq!(detail["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(detail["pending_approvals"].as_array().unwrap().len(), 1);
    assert_eq!(detail["pending_approvals"][0]["can_approve"], true);
    assert_eq!(detail["artifacts"].as_array().unwrap().len(), 1);
    assert_eq!(
        detail["artifacts"][0]["artifact_id"].as_str().unwrap(),
        artifact.artifact_id
    );
    assert!(detail["artifacts"][0].get("blob_id").is_none());

    // Cross-owner (Bob & Admin!) CANNOT read Alice's sessions
    for foreign_token in [&token_b, &token_m] {
        let foreign_list = json_body(
            http_call(&app, "GET", "/api/v1/sessions", Some(foreign_token), None).await,
        )
        .await?;
        assert_eq!(foreign_list["items"].as_array().unwrap().len(), 0);
        assert_eq!(
            http_call(
                &app,
                "GET",
                &format!("/api/v1/sessions/{}", s1.session_id.0),
                Some(foreign_token),
                None,
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
    }

    // Pending approvals inbox isolation
    let inbox_a = json_body(
        http_call(&app, "GET", "/api/v1/approvals/pending", Some(&token_a), None).await,
    )
    .await?;
    assert_eq!(inbox_a["items"].as_array().unwrap().len(), 2);

    let inbox_b = json_body(
        http_call(&app, "GET", "/api/v1/approvals/pending", Some(&token_b), None).await,
    )
    .await?;
    assert_eq!(inbox_b["items"].as_array().unwrap().len(), 0);

    let inbox_m = json_body(
        http_call(&app, "GET", "/api/v1/approvals/pending", Some(&token_m), None).await,
    )
    .await?;
    let m_items = inbox_m["items"].as_array().unwrap();
    assert_eq!(m_items.len(), 1);
    assert_eq!(
        m_items[0]["request_id"].as_str().unwrap(),
        req_maint.request_id.to_string()
    );
    assert_eq!(m_items[0]["can_approve"], true);
    assert_eq!(m_items[0]["is_owner"], false);

    Ok(())
}

async fn workbench_router(
    root: &Path,
    runtime: Arc<SqliteRuntimeStateStore>,
    access: Arc<SqliteAccessStore>,
    auth: Arc<TeamAuthService>,
    containers: Arc<session_workspace::FakeContainer>,
) -> Result<(Router, Arc<WorkspaceService>)> {
    let users = root.join("users");
    let workspace = Arc::new(
        WorkspaceService::new(runtime.clone(), users.clone())?
            .with_session_containers(containers.clone()),
    );
    let governance_app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_team_risk_policy_path(root.join("risk-policy.toml"))
        .with_database_url(format!("sqlite://{}", root.join("state.db").display()))
        .with_sqlite_runtime_state_store(runtime.as_ref().clone())
        .with_workspace_root(users.clone())
        .with_session_workspace(workspace.clone())
        .build()
        .await?;
    let app = zen_agent_service::team_auth::router(
        zen_agent_service::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
            .with_resources(runtime.clone(), access)
            .with_workspace_files(runtime, users)?
            .with_session_containers(containers)?
            .with_governance_app(governance_app),
    );
    Ok((app, workspace))
}

#[tokio::test]
async fn team_sessions_prompt_approval_decision_and_artifact_save_end_to_end() -> Result<()> {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let temp = tempfile::tempdir()?;
    let policy = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/policies/team-risk-policy.toml"),
    )?;
    std::fs::write(temp.path().join("risk-policy.toml"), policy)?;
    let db_path = temp.path().join("state.db");
    let ttl_policy = ApprovalTtlPolicy::new(
        DEFAULT_APPROVAL_REQUEST_TTL_SECONDS,
        MAX_SESSION_GRANT_TTL_SECONDS,
        MAX_EXACT_RULE_GRANT_TTL_SECONDS,
    )?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl_policy.clone()).await?,
    );
    let auth = Arc::new(
        TeamAuthService::new(store.clone(), store.clone(), Some(Arc::new(Provider))).await?,
    );
    let containers = Arc::new(session_workspace::FakeContainer::default());
    let access_path = temp.path().join("access.sqlite3");
    let access = Arc::new(SqliteAccessStore::connect(&access_path).await?);
    let (app, workspace_service) = workbench_router(
        temp.path(),
        store.clone(),
        access.clone(),
        auth.clone(),
        containers.clone(),
    )
    .await?;

    let (user_a, actor_a, token_a) = login_user(&auth, &store, "Alice", OrgRole::Member).await?;
    let (_user_b, _actor_b, token_b) = login_user(&auth, &store, "Bob", OrgRole::Member).await?;
    let (_, _, revoked_token) = login_user(&auth, &store, "Revoked", OrgRole::Member).await?;
    let (admin_m, admin_actor, token_m) =
        login_user(&auth, &store, "MaintainerAdmin", OrgRole::Admin).await?;

    let project_id = ProjectId(uuid::Uuid::new_v4());
    store
        .apply_team_governance(
            &admin_actor,
            &zen_agent_ports::TeamGovernanceChange::CreateProject {
                project_id,
                name: "Shared".into(),
            },
        )
        .await?;
    store
        .apply_team_governance(
            &admin_actor,
            &zen_agent_ports::TeamGovernanceChange::ProjectMember {
                project_id,
                user_id: user_a.user_id,
                role: Some(ProjectRole::Developer),
            },
        )
        .await?;
    store
        .apply_team_governance(
            &admin_actor,
            &zen_agent_ports::TeamGovernanceChange::ProjectMember {
                project_id,
                user_id: admin_m.user_id,
                role: Some(ProjectRole::Maintainer),
            },
        )
        .await?;

    let ws = workspace_service.ensure_default(&actor_a).await?;
    let session = workspace_service
        .create_session(&actor_a, Some(&ws.workspace_id), None)
        .await?;
    workspace_service
        .prepare_session(&actor_a, &session.session_id, &[])
        .await?;
    std::fs::write(
        session
            .authorization_root
            .join("workspace/outputs/deliverable.txt"),
        b"web loop artifact bytes",
    )?;
    let artifact = workspace_service
        .deliver_artifact(&actor_a, &session.session_id, "deliverable.txt")
        .await
        .context("exporting the workbench fixture artifact")?;

    // 1. Cross-owner cannot submit prompt to Alice's session
    assert_eq!(
        http_call(
            &app,
            "POST",
            &format!("/api/v1/sessions/{}/prompts", session.session_id.0),
            Some(&token_b),
            Some(serde_json::json!({ "prompt_text": "hijack" })),
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    // 2. Owner submits prompt and reads transcript via GET /api/v1/sessions/:id
    let prompt_input = serde_json::json!({
        "prompt_text": "hello from web workbench",
        "turn_id": uuid::Uuid::new_v4().to_string(),
    });
    let prompt_resp = http_call(
        &app,
        "POST",
        &format!("/api/v1/sessions/{}/prompts", session.session_id.0),
        Some(&token_a),
        Some(prompt_input.clone()),
    )
    .await;
    assert_eq!(prompt_resp.status(), StatusCode::OK);
    let prompt_json = json_body(prompt_resp).await?;
    assert_eq!(prompt_json["task_lifecycle_state"], "COMPLETED");
    assert!(!prompt_json["assistant_text"].as_str().unwrap_or("").is_empty());
    let retry = http_call(
        &app,
        "POST",
        &format!("/api/v1/sessions/{}/prompts", session.session_id.0),
        Some(&token_a),
        Some(prompt_input),
    )
    .await;
    // The admission contract rejects duplicate turns instead of executing again.
    assert_eq!(retry.status(), StatusCode::CONFLICT);
    assert_eq!(json_body(retry).await?["error"], "prompt.turn_id.conflict");

    let detail_after_prompt = json_body(
        http_call(
            &app,
            "GET",
            &format!("/api/v1/sessions/{}", session.session_id.0),
            Some(&token_a),
            None,
        )
        .await,
    )
    .await?;
    let msgs = detail_after_prompt["messages"].as_array().unwrap();
    assert_eq!(detail_after_prompt["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(detail_after_prompt["tasks"][0]["task_id"], prompt_json["task_id"]);
    assert_eq!(
        msgs.iter().filter(|m| m["role"] == "user" && m["text"] == "hello from web workbench").count(),
        1,
        "retrying a turn must not execute or append its prompt twice"
    );
    assert!(msgs.iter().any(|m| m["role"] == "assistant"));

    // 3. Submit a maintainer-routed publish_document tool prompt via HTTP
    let publish_prompt = format!(
        "tool:workspace.publish_document {}",
        serde_json::json!({
            "artifact_id": artifact.artifact_id,
            "project_id": project_id,
            "document_path": "published/deliverable.txt"
        })
    );
    let wait_resp = http_call(
        &app,
        "POST",
        &format!("/api/v1/sessions/{}/prompts", session.session_id.0),
        Some(&token_a),
        Some(serde_json::json!({ "prompt_text": publish_prompt })),
    )
    .await;
    assert_eq!(wait_resp.status(), StatusCode::OK);
    let wait_json = json_body(wait_resp).await?;
    assert_eq!(wait_json["task_lifecycle_state"], "WAITING_APPROVAL");
    let req_id = wait_json["approval_request_id"].as_str().unwrap();

    // Non-member Bob gets 404; Owner Alice cannot self-approve (403)
    let decide_path = format!(
        "/api/v1/sessions/{}/approvals/{req_id}/decide",
        session.session_id.0
    );
    assert_eq!(
        http_call(
            &app,
            "POST",
            &decide_path,
            Some(&token_b),
            Some(serde_json::json!({ "decision": "approve", "scope": "once" })),
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        http_call(
            &app,
            "POST",
            &decide_path,
            Some(&token_a),
            Some(serde_json::json!({ "decision": "approve", "scope": "once" })),
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    let legacy_owner = OwnerKey::new("https://mobile.fixture", "legacy-alice", "instance")?;
    let session_id = session.session_id.0.to_string();
    access
        .bind_session(&legacy_owner, &session_id, None)
        .await?;
    let command = OutputCommand {
        client_output_id: uuid::Uuid::new_v4().to_string(),
        preset_id: "generic".into(),
        preset_revision: "1".into(),
        artifact_refs: vec![
            ArtifactRef {
                artifact_id: uuid::Uuid::new_v4().to_string(),
            },
            ArtifactRef {
                artifact_id: uuid::Uuid::new_v4().to_string(),
            },
        ],
        question: "retained output".into(),
    };
    let OutputClaim::Created(output) = access
        .claim_output(
            &legacy_owner,
            &session_id,
            &command,
            &FrozenOutputContext::from_value(serde_json::json!({"sources": []}))?,
            "preset",
            &uuid::Uuid::new_v4().to_string(),
        )
        .await?
    else {
        anyhow::bail!("expected a fresh retained output");
    };
    access.backfill_team_ownership(&store).await?;
    let output_path = format!("/api/v1/team/outputs/{}", output.output_id);
    assert_eq!(
        http_call(&app, "GET", &output_path, Some(&token_a), None)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        http_call(
            &app,
            "POST",
            "/auth/token/revoke",
            Some(&revoked_token),
            None
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );

    drop(app);
    drop(workspace_service);
    drop(auth);
    drop(store);
    access.close().await;
    drop(access);

    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl_policy.clone()).await?,
    );
    let access = Arc::new(SqliteAccessStore::connect(&access_path).await?);
    let auth = Arc::new(TeamAuthService::new(store.clone(), store.clone(), None).await?);
    let (app, _) = workbench_router(temp.path(), store, access, auth, containers).await?;
    let rejected = http_call(&app, "GET", "/api/v1/me", Some(&revoked_token), None).await;
    assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(json_body(rejected).await?["error"], "invalid_token");
    let retained = http_call(&app, "GET", &output_path, Some(&token_a), None).await;
    assert_eq!(retained.status(), StatusCode::OK);
    let retained = json_body(retained).await?;
    assert_eq!(retained["output_id"], output.output_id);
    assert_eq!(retained["owner_id"], user_a.user_id.0.to_string());
    assert_eq!(
        http_call(&app, "GET", &output_path, Some(&token_b), None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let pending = http_call(
        &app,
        "GET",
        "/api/v1/approvals/pending",
        Some(&token_m),
        None,
    )
    .await;
    assert_eq!(pending.status(), StatusCode::OK);
    let pending = json_body(pending).await?;
    assert!(pending["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["request_id"] == req_id));

    // Maintainer approves via HTTP -> continues task & commits document
    let maint_decide = http_call(
        &app,
        "POST",
        &decide_path,
        Some(&token_m),
        Some(serde_json::json!({ "decision": "approve", "scope": "once", "note": "LGTM" })),
    )
    .await;
    assert_eq!(maint_decide.status(), StatusCode::OK);
    let maint_json = json_body(maint_decide).await?;
    assert!(
        matches!(
            maint_json["approval_state"].as_str(),
            Some("APPROVED" | "CONSUMED")
        ),
        "unexpected approval_state: {maint_json}"
    );

    let resumed = http_call(
        &app,
        "GET",
        &format!("/api/v1/sessions/{session_id}"),
        Some(&token_a),
        None,
    )
    .await;
    assert_eq!(resumed.status(), StatusCode::OK);
    let resumed = json_body(resumed).await?;
    let resumed_task = resumed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["task_id"] == wait_json["task_id"])
        .expect("resumed task");
    assert_eq!(resumed_task["lifecycle_state"], "COMPLETED");

    // 4. Owner can deny their own escalated request
    let deny_prompt = format!(
        "tool:workspace.publish_document {}",
        serde_json::json!({
            "artifact_id": artifact.artifact_id,
            "project_id": project_id,
            "document_path": "published/denied.txt"
        })
    );
    let deny_wait = json_body(
        http_call(
            &app,
            "POST",
            &format!("/api/v1/sessions/{}/prompts", session.session_id.0),
            Some(&token_a),
            Some(serde_json::json!({ "prompt_text": deny_prompt })),
        )
        .await,
    )
    .await?;
    let deny_req_id = deny_wait["approval_request_id"].as_str().unwrap();
    let deny_resp = http_call(
        &app,
        "POST",
        &format!(
            "/api/v1/sessions/{}/approvals/{deny_req_id}/decide",
            session.session_id.0
        ),
        Some(&token_a),
        Some(serde_json::json!({ "decision": "deny", "note": "cancel publish" })),
    )
    .await;
    assert_eq!(deny_resp.status(), StatusCode::OK);
    assert_eq!(json_body(deny_resp).await?["approval_state"], "DENIED");

    // 5. Save session artifact back to Workspace (+ conflict 409 & cross-owner 404)
    let save_path = format!(
        "/api/v1/sessions/{}/artifacts/{}/save",
        session.session_id.0, artifact.artifact_id
    );
    assert_eq!(
        http_call(
            &app,
            "POST",
            &save_path,
            Some(&token_b),
            Some(serde_json::json!({ "logical_path": "outputs/saved.txt" })),
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let saved = http_call(
        &app,
        "POST",
        &save_path,
        Some(&token_a),
        Some(serde_json::json!({ "logical_path": "outputs/saved.txt" })),
    )
    .await;
    assert_eq!(saved.status(), StatusCode::CREATED);
    let saved_json = json_body(saved).await?;
    assert_eq!(saved_json["file"]["version"], 1);
    assert_eq!(saved_json["file"]["logical_path"], "outputs/saved.txt");

    // Conflict without expected_version
    assert_eq!(
        http_call(
            &app,
            "POST",
            &save_path,
            Some(&token_a),
            Some(serde_json::json!({ "logical_path": "outputs/saved.txt" })),
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    // Explicit expected_version: 1 succeeds at v2
    let saved_v2 = http_call(
        &app,
        "POST",
        &save_path,
        Some(&token_a),
        Some(serde_json::json!({ "logical_path": "outputs/saved.txt", "expected_version": 1 })),
    )
    .await;
    assert_eq!(saved_v2.status(), StatusCode::CREATED);
    assert_eq!(json_body(saved_v2).await?["file"]["version"], 2);

    Ok(())
}
