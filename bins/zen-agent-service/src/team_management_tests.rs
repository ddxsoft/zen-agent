use anyhow::Result;
use axum::{
    body::{to_bytes, Body},
    Router,
};
use http::{Request, StatusCode};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{OrgRole, ProjectId, ProjectRole, TeamProject, TeamUser, UserId};
use zen_agent_ports::{TeamIdentityStorePort, WorkspaceStorePort};

struct Fixture {
    _temp: tempfile::TempDir,
    store: Arc<SqliteRuntimeStateStore>,
    pool: sqlx::SqlitePool,
    router: Router,
    users: Vec<TeamUser>,
    tokens: Vec<String>,
}

#[tokio::test]
async fn team_data_claims_mode_keeps_normal_routes_closed() -> Result<()> {
    let mut f = Fixture::new().await?;
    sqlx::query("INSERT INTO sessions(session_id,owner_id,workspace_id,lifecycle_state,created_at,updated_at) VALUES(?,'00000000-0000-0000-0000-000000000000','legacy','IDLE',datetime('now'),datetime('now'))")
        .bind(uuid::Uuid::new_v4().to_string()).execute(&f.pool).await?;
    let claim = uuid::Uuid::new_v4().to_string();
    let digest = "a".repeat(64);
    sqlx::query("INSERT INTO team_data_migration_issues(source_item_id,source_database,source_table,source_row_id,source_sha256,aggregate_id,aggregate_sha256,reason,state,claim_id,target_user_id,proposed_by,expires_at) VALUES(?,'fixture','sessions','fixture',?,? ,?,'unknown','proposed',?,?,?,unixepoch()+3600)")
        .bind("b".repeat(64)).bind(&digest).bind("c".repeat(64)).bind(&digest).bind(&claim)
        .bind(f.users[0].user_id.0.to_string()).bind(f.users[2].user_id.0.to_string()).execute(&f.pool).await?;
    let auth = Arc::new(zen_agent_app::team_auth::TeamAuthService::new(f.store.clone(), f.store.clone(), None).await?);
    // Even accidentally configured ordinary dependencies must not add routes.
    f.router = crate::team_auth::confirmations_router(
        crate::team_auth::TeamIngress::new(auth,"https://zen.example",None)?
            .with_workspace_files(f.store.clone(),f._temp.path().join("data"))?
    );
    for path in ["/api/v1/workspaces", "/api/v1/team/users", "/api/v1/team/projects", "/api/v1/team/policy", "/api/v1/sessions", "/zenagent.control.v1.SessionControl/ListSessions", "/api/v1/artifacts/example/content"] {
        assert_eq!(f.request(0,"GET",path,None).await?.0, StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(f.request(0,"POST","/api/v1/workspaces",Some(json!({"name":"must not create"}))).await?.0,StatusCode::FORBIDDEN);
    let (status,who)=f.request(0,"GET","/api/v1/me",None).await?;
    assert_eq!(status,StatusCode::OK);
    assert_eq!(who["maintenance_mode"],true);
    assert_eq!(f.request(0,"GET","/health/ready",None).await?.1["data_ready"],false);
    let (status,own)=f.request(0,"GET","/api/v1/team/data-claims",None).await?;
    assert_eq!(status,StatusCode::OK); assert_eq!(own["items"].as_array().unwrap().len(),1);
    assert!(f.request(1,"GET","/api/v1/team/data-claims",None).await?.1["items"].as_array().unwrap().is_empty());
    let path=format!("/api/v1/team/data-claims/{claim}/confirm");
    assert_eq!(f.request(2,"POST",&path,Some(json!({"source_sha256":digest}))).await?.0,StatusCode::NOT_FOUND);
    assert_eq!(f.request(0,"POST",&path,Some(json!({"source_sha256":digest,"target_user_id":f.users[1].user_id.0.to_string()}))).await?.0,StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(f.request(0,"POST",&path,Some(json!({"source_sha256":digest}))).await?.0,StatusCode::OK);
    assert_eq!(f.request(0,"GET","/api/v1/team/data-claims",None).await?.1["items"][0]["confirmed"],true);
    let anonymous=f.router.clone().oneshot(Request::builder().uri("/api/v1/team/data-claims").header("host","zen.example").body(Body::empty())?).await?;
    assert_eq!(anonymous.status(),StatusCode::UNAUTHORIZED);
    let web=f.router.clone().oneshot(Request::builder().uri("/team/").header("host","zen.example").body(Body::empty())?).await?;
    assert_eq!(web.status(),StatusCode::OK);
    assert_eq!(f.request(0,"GET","/auth/device",None).await?.0,StatusCode::OK);
    f.store.set_user_enabled(&f.users[0].user_id,false).await?;
    assert_eq!(f.request(0,"POST",&path,Some(json!({"source_sha256":digest}))).await?.0,StatusCode::UNAUTHORIZED);
    Ok(())
}

impl Fixture {
    async fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}?mode=rwc",
            temp.path().join("management.db").display()
        );
        let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
        let pool = sqlx::SqlitePool::connect(&url).await?;
        let mut users = Vec::new();
        let mut tokens = Vec::new();
        for (index, role) in [OrgRole::Member, OrgRole::Member, OrgRole::Admin]
            .into_iter()
            .enumerate()
        {
            let user = TeamUser {
                user_id: UserId(uuid::Uuid::new_v4()),
                display_name: format!("user-{index}"),
                org_role: role,
                enabled: true,
            };
            store.create_user(&user).await?;
            let token = format!("zen_{:064x}", index + 91);
            sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'management','web',9999999999)")
                .bind(zen_agent_app::team_auth::credential_hash(&token)).bind(user.user_id.0.to_string()).execute(&pool).await?;
            users.push(user);
            tokens.push(token);
        }
        let auth = Arc::new(
            zen_agent_app::team_auth::TeamAuthService::new(store.clone(), store.clone(), None)
                .await?,
        );
        let router = crate::team_auth::router(
            crate::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
                .with_workspace_files(store.clone(), temp.path().join("data"))?,
        );
        Ok(Self {
            _temp: temp,
            store,
            pool,
            router,
            users,
            tokens,
        })
    }

    async fn request(
        &self,
        user: usize,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value)> {
        let response = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("host", "zen.example")
                    .header("origin", "https://zen.example")
                    .header("authorization", format!("Bearer {}", self.tokens[user]))
                    .header("content-type", "application/json")
                    .body(body.map_or_else(Body::empty, |v| Body::from(v.to_string())))?,
            )
            .await?;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
        Ok((
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        ))
    }
}

#[tokio::test]
async fn team_management_admin_scope_and_audit() -> Result<()> {
    let f = Fixture::new().await?;
    assert_eq!(
        f.request(2, "GET", "/api/v1/team/users?limit=1", None)
            .await?
            .0,
        StatusCode::OK
    );
    assert_eq!(
        f.request(2, "GET", "/api/v1/team/users?limit=0", None)
            .await?
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        f.request(0, "GET", "/api/v1/team/policy", None).await?.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.request(2, "GET", "/api/v1/team/policy", None).await?.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        f.request(0, "GET", "/api/v1/team/users", None).await?.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.request(
            0,
            "POST",
            "/api/v1/team/users",
            Some(json!({"display_name":"denied"}))
        )
        .await?
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, created) = f
        .request(
            2,
            "POST",
            "/api/v1/team/users",
            Some(json!({"display_name":"new-member"})),
        )
        .await?;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["org_role"], "member");
    assert!(created["user_id"].as_str().is_some());
    assert!(f
        .request(
            2,
            "POST",
            "/api/v1/team/users",
            Some(json!({"display_name":"x","org_role":"admin"}))
        )
        .await?
        .0
        .is_client_error());
    let (status, project) = f
        .request(
            2,
            "POST",
            "/api/v1/team/projects",
            Some(json!({"name":"office"})),
        )
        .await?;
    assert_eq!(status, StatusCode::CREATED);
    let id = ProjectId(uuid::Uuid::parse_str(
        project["project_id"].as_str().unwrap(),
    )?);
    f.store
        .set_project_member(&id, &f.users[0].user_id, ProjectRole::Developer)
        .await?;
    assert_eq!(
        f.request(0, "GET", "/api/v1/team/projects", None).await?.1["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        f.request(1, "GET", "/api/v1/team/projects", None).await?.1["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let path = format!("/api/v1/team/projects/{}/members", id.0);
    assert_eq!(f.request(0, "GET", &path, None).await?.0, StatusCode::OK);
    assert_eq!(
        f.request(1, "GET", &path, None).await?.0,
        StatusCode::NOT_FOUND
    );
    let first = f
        .request(2, "GET", "/api/v1/team/users?limit=1", None)
        .await?
        .1;
    assert_eq!(first["items"].as_array().unwrap().len(), 1);
    let next = format!(
        "/api/v1/team/users?limit=1&cursor={}",
        first["next_cursor"].as_str().unwrap()
    );
    assert_ne!(
        first["items"][0]["user_id"],
        f.request(2, "GET", &next, None).await?.1["items"][0]["user_id"]
    );
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM team_audit_events WHERE reason_code IN ('team.user.created','team.project.created')").fetch_one(&f.pool).await?;
    assert_eq!(audits, 2);
    sqlx::query("CREATE TRIGGER fail_management_audit BEFORE INSERT ON team_audit_events WHEN NEW.reason_code='team.user.created' BEGIN SELECT RAISE(ABORT,'fixture'); END").execute(&f.pool).await?;
    assert_eq!(
        f.request(
            2,
            "POST",
            "/api/v1/team/users",
            Some(json!({"display_name":"rolled-back"}))
        )
        .await?
        .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM team_users WHERE display_name='rolled-back'"
        )
        .fetch_one(&f.pool)
        .await?,
        0
    );
    let stale = zen_agent_domain::ActorContext::from_verified(
        &f.users[2],
        zen_agent_domain::ExecutionOrigin::RemoteHttp,
    );
    sqlx::query("UPDATE team_users SET org_role='member' WHERE user_id=?")
        .bind(f.users[2].user_id.0.to_string())
        .execute(&f.pool)
        .await?;
    assert_eq!(
        f.request(
            2,
            "POST",
            "/api/v1/team/projects",
            Some(json!({"name":"stale-admin"}))
        )
        .await?
        .0,
        StatusCode::FORBIDDEN
    );
    assert!(f
        .store
        .apply_team_governance(
            &stale,
            &zen_agent_ports::TeamGovernanceChange::CreateProject {
                project_id: ProjectId(uuid::Uuid::new_v4()),
                name: "stale-snapshot".into(),
            }
        )
        .await
        .is_err());
    use zen_agent_ports::PolicyEvaluatorPort;
    let tool = zen_agent_domain::ToolSpec::native(
        "native.shell.run",
        "registered",
        zen_agent_domain::ToolInputSchema::object(vec![]),
    )
    .with_risk_class(zen_agent_domain::ToolRiskClass::ExecuteProcess);
    let source = format!(
        "{}\n[tools.\"native.shell.run\"]\ndecision = \"deny\"\n",
        include_str!("../../../packaging/policies/team-risk-policy.toml")
    );
    let policy = zen_agent_adapters::TomlRiskPolicyEvaluator::from_toml(&source, &[tool])?;
    let summary = policy.team_policy_summary().unwrap();
    assert_eq!(summary.revision, policy.revision());
    assert_eq!(summary.tools["native.shell.run"].decision, "deny");
    assert_eq!(summary.risk["execute_process"], "approve_session");
    Ok(())
}

#[tokio::test]
async fn team_management_owned_workspaces() -> Result<()> {
    let f = Fixture::new().await?;
    let other = f
        .store
        .ensure_default_workspace(&f.users[1].user_id)
        .await?;
    let (status, first) = f.request(0, "GET", "/api/v1/workspaces", None).await?;
    assert_eq!(status, StatusCode::OK);
    let own_default = first["default_workspace_id"].as_str().unwrap();
    assert_ne!(own_default, other.workspace_id.0);
    assert_eq!(first["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        f.request(0, "GET", "/api/v1/workspaces", None).await?.1["default_workspace_id"],
        own_default
    );
    let (status, workspace) = f
        .request(
            0,
            "POST",
            "/api/v1/workspaces",
            Some(json!({"name":"private","project_id":null})),
        )
        .await?;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(workspace["owner_id"], f.users[0].user_id.0.to_string());
    assert!(f
        .request(
            0,
            "POST",
            "/api/v1/workspaces",
            Some(json!({"name":"spoof","owner_id":f.users[1].user_id}))
        )
        .await?
        .0
        .is_client_error());
    let admin = f.request(2, "GET", "/api/v1/workspaces", None).await?.1;
    assert!(admin["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|w| w["owner_id"] == f.users[2].user_id.0.to_string()));
    let project = ProjectId(uuid::Uuid::new_v4());
    f.store
        .create_project(&TeamProject {
            project_id: project,
            name: "project".into(),
            enabled: true,
        })
        .await?;
    assert_eq!(
        f.request(
            0,
            "POST",
            "/api/v1/workspaces",
            Some(json!({"name":"denied","project_id":project}))
        )
        .await?
        .0,
        StatusCode::NOT_FOUND
    );
    f.store
        .set_project_member(&project, &f.users[0].user_id, ProjectRole::Developer)
        .await?;
    let (status, _) = f
        .request(
            0,
            "POST",
            "/api/v1/workspaces",
            Some(json!({"name":"project","project_id":project})),
        )
        .await?;
    assert_eq!(status, StatusCode::CREATED);
    f.store
        .remove_project_member(&project, &f.users[0].user_id)
        .await?;
    let visible = f.request(0, "GET", "/api/v1/workspaces", None).await?.1;
    assert!(visible["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|w| w["project_id"].is_null()));
    Ok(())
}

#[tokio::test]
async fn team_management_file_versions_are_owned() -> Result<()> {
    let f = Fixture::new().await?;
    let workspace = f.request(0, "GET", "/api/v1/workspaces", None).await?.1;
    let id = workspace["default_workspace_id"].as_str().unwrap();
    let path = format!("/api/v1/workspaces/{id}/files");
    let repository = format!("/api/v1/workspaces/{id}/repository");
    assert!(f.request(0, "GET", &repository, None).await?.1.is_null());
    let binding = zen_agent_domain::RepositoryBinding {
        binding_id: zen_agent_domain::RepositoryBindingId(uuid::Uuid::new_v4()),
        owner_id: f.users[0].user_id,
        workspace_id: zen_agent_domain::WorkspaceId(id.into()),
        project_id: None,
        remote_url: "https://git.example/team/repo.git".into(),
        default_ref: "refs/heads/main".into(),
        credential_id: "host-only-credential".into(),
        binding_version: 1,
        publish_enabled: false,
    };
    sqlx::query("INSERT INTO repository_bindings(workspace_id,owner_id,binding_id,binding_version,active,body) VALUES(?,?,?,1,1,?)")
        .bind(id).bind(f.users[0].user_id.0.to_string()).bind(binding.binding_id.0.to_string())
        .bind(serde_json::to_string(&binding)?).execute(&f.pool).await?;
    let visible = f.request(0, "GET", &repository, None).await?.1;
    assert_eq!(visible["remote_url"], binding.remote_url);
    assert!(visible.get("credential_id").is_none());
    assert!(visible.get("owner_id").is_none());
    // The same raw body contract as browser File fetch; larger than the JSON limit.
    async fn upload(
        f: &Fixture,
        path: &str,
        expected: Option<u64>,
        bytes: Vec<u8>,
    ) -> Result<(StatusCode, Value)> {
        let uri = format!(
            "{path}?logical_path=notes.txt{}",
            expected.map_or(String::new(), |v| format!("&expected_version={v}"))
        );
        let response = f
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("host", "zen.example")
                    .header("origin", "https://zen.example")
                    .header("authorization", format!("Bearer {}", f.tokens[0]))
                    .header("content-length", bytes.len())
                    .body(Body::from(bytes))?,
            )
            .await?;
        let status = response.status();
        Ok((
            status,
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await?)?,
        ))
    }
    let (status, first) = upload(&f, &path, None, vec![b'a'; 9000]).await?;
    assert_eq!(status, StatusCode::CREATED);
    let (status, second) = upload(&f, &path, Some(1), vec![b'b'; 9001]).await?;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(second["version"], 2);
    let versions = format!("{path}/{}/versions", first["file_id"].as_str().unwrap());
    let (status, page) = f
        .request(0, "GET", &format!("{versions}?limit=1"), None)
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["version"], 1);
    assert_eq!(page["items"][0]["size"], 9000);
    assert!(page["items"][0]["created_at"].is_number());
    assert!(page["items"][0].get("blob_id").is_none());
    let next = f
        .request(
            0,
            "GET",
            &format!(
                "{versions}?cursor={}&limit=1",
                page["next_cursor"].as_str().unwrap()
            ),
            None,
        )
        .await?
        .1;
    assert_eq!(next["items"][0]["version"], 2);
    assert!(next["next_cursor"].is_null());
    for other in [1, 2] {
        assert_eq!(
            f.request(other, "GET", &versions, None).await?.0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        f.request(0, "GET", &format!("{versions}?limit=101"), None)
            .await?
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        upload(&f, &path, Some(1), vec![b'c'; 9002]).await?.0,
        StatusCode::CONFLICT
    );
    let current = f.request(0, "GET", &path, None).await?.1;
    assert_eq!(current[0]["version"], 2);
    let response = f
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("{versions}/1/content"))
                .header("host", "zen.example")
                .header("authorization", format!("Bearer {}", f.tokens[0]))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(response.into_body(), 20000).await?.as_ref(),
        vec![b'a'; 9000]
    );
    assert_eq!(
        f.request(
            0,
            "DELETE",
            &format!("{path}/{}", first["file_id"].as_str().unwrap()),
            None
        )
        .await?
        .0,
        StatusCode::NO_CONTENT
    );
    assert!(f
        .request(0, "GET", &path, None)
        .await?
        .1
        .as_array()
        .unwrap()
        .is_empty());
    Ok(())
}
