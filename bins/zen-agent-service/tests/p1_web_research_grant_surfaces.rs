#![cfg(all(feature = "edition-team", feature = "edition-personal"))]

#[path = "support/v0221_retrieval.rs"]
mod fixture;

use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    SessionId, SessionRecord, UserId, WebResearchGrantLimits, WebResearchScope, WorkspaceId,
};
use zen_agent_ports::{SessionStorePort, WebResearchGrantStorePort};

fn scope(record: &SessionRecord) -> WebResearchScope {
    WebResearchScope {
        workspace_id: WorkspaceId(record.workspace_id.clone()),
        session_id: record.session_id.clone(),
        owner_id: record.owner_id.clone(),
    }
}

#[tokio::test]
async fn personal_can_read_and_revoke_but_plain_grpc_cannot_create() -> Result<()> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, CreateWebResearchGrantRequest,
        GetWebResearchGrantRequest, RevokeWebResearchGrantRequest,
    };

    let fixture =
        fixture::RetrievalProductFixture::start(fixture::Script::TavilyLive, vec![], true, 20, 5)
            .await?;
    let session_id = fixture.session.clone();
    let record = fixture
        .store
        .get_session(&SessionId(Uuid::parse_str(&session_id)?))
        .await?
        .unwrap();
    let mut client = SessionControlClient::connect(fixture.endpoint.clone()).await?;
    let get = GetWebResearchGrantRequest {
        session_id: session_id.clone(),
    };
    assert!(client
        .get_web_research_grant(get.clone())
        .await?
        .into_inner()
        .grant
        .is_none());
    let create = CreateWebResearchGrantRequest {
        session_id: session_id.clone(),
        ..Default::default()
    };
    assert_eq!(
        client
            .create_web_research_grant(create.clone())
            .await
            .unwrap_err()
            .code(),
        tonic::Code::FailedPrecondition
    );
    assert_eq!(
        client
            .create_web_research_grant(CreateWebResearchGrantRequest {
                credit_cap: Some(0),
                ..create
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );

    let grant = fixture
        .store
        .create_web_research_grant(
            &scope(&record),
            &WebResearchGrantLimits::default(),
            "fixture-config",
            "fixture-policy",
            OffsetDateTime::now_utc(),
        )
        .await?;
    let read = client
        .get_web_research_grant(get.clone())
        .await?
        .into_inner();
    assert!(!read.creation_available);
    assert_eq!(read.grant.unwrap().grant_id, grant.grant_id.to_string());
    let revoked = client
        .revoke_web_research_grant(RevokeWebResearchGrantRequest {
            session_id,
            grant_id: grant.grant_id.to_string(),
            authorization_revision: grant.authorization_revision,
        })
        .await?
        .into_inner();
    assert_eq!(revoked.grant.unwrap().status, "revoked");
    assert_eq!(
        client
            .get_web_research_grant(get)
            .await?
            .into_inner()
            .grant
            .unwrap()
            .status,
        "revoked"
    );
    fixture.shutdown().await
}

#[tokio::test]
async fn team_http_scopes_status_and_revoke_to_the_owner_with_creation_disabled() -> Result<()> {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use std::sync::Arc;
    use tower::ServiceExt;
    use zen_agent_app::team_auth::TeamAuthService;
    use zen_agent_domain::{OrgRole, SessionLifecycleState, TeamUser};
    use zen_agent_ports::TeamIdentityStorePort;

    let temp = tempfile::tempdir()?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect(&format!(
            "sqlite://{}?mode=rwc",
            temp.path().join("team.sqlite3").display()
        ))
        .await?,
    );
    let auth = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let mut users = Vec::new();
    for name in ["owner", "other"] {
        let user = store
            .create_user(&TeamUser {
                user_id: UserId(Uuid::new_v4()),
                display_name: name.into(),
                org_role: OrgRole::Member,
                enabled: true,
            })
            .await?;
        let pairing = auth
            .issue_pairing_code(user.user_id.clone(), None, Some("cli"), name, Some(300))
            .await?;
        let token = auth
            .redeem_pairing_code(&pairing.pairing_code, "cli", name)
            .await?
            .token;
        users.push((user.user_id, token));
    }
    let now = OffsetDateTime::now_utc();
    let record = store
        .create_session(SessionRecord {
            owner_id: users[0].0.clone(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "research-workspace".into(),
            authorization_root: temp.path().to_path_buf(),
            working_directory: temp.path().to_path_buf(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let grant = store
        .create_web_research_grant(
            &scope(&record),
            &WebResearchGrantLimits::default(),
            "fixture-config",
            "fixture-policy",
            now,
        )
        .await?;
    let ingress = zen_agent_service::team_auth::TeamIngress::authentication_only_with_origin(
        None,
        Some("https://zen.internal.example.com"),
        store,
        None,
    )
    .await?;
    let router = zen_agent_service::team_auth::router(ingress);
    let uri = format!(
        "/api/v1/sessions/{}/web-research-grant",
        record.session_id.0
    );
    let call = |method: &str, token: Option<&str>, body: String| {
        let mut request = Request::builder()
            .method(method)
            .uri(&uri)
            .header("host", "zen.internal.example.com")
            .header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        router
            .clone()
            .oneshot(request.body(Body::from(body)).unwrap())
    };
    assert_eq!(
        call("GET", None, String::new()).await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call("GET", Some(&users[1].1), String::new())
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    let owner = Some(users[0].1.as_str());
    assert_eq!(
        call("POST", owner, "{}".into()).await?.status(),
        StatusCode::CONFLICT
    );
    let read = call("GET", owner, String::new()).await?;
    assert_eq!(read.status(), StatusCode::OK);
    let read: serde_json::Value = serde_json::from_slice(&to_bytes(read.into_body(), 8192).await?)?;
    assert_eq!(read["creation_available"], false);
    assert_eq!(read["grant"]["grant_id"], grant.grant_id.to_string());
    assert!(read["grant"].get("config_digest").is_none());
    let delete = |revision| {
        serde_json::json!({"grant_id":grant.grant_id,"authorization_revision":revision}).to_string()
    };
    assert_eq!(
        call("DELETE", owner, delete(grant.authorization_revision + 1))
            .await?
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(
            "DELETE",
            Some(&users[1].1),
            delete(grant.authorization_revision)
        )
        .await?
        .status(),
        StatusCode::NOT_FOUND
    );
    let revoked = call("DELETE", owner, delete(grant.authorization_revision)).await?;
    assert_eq!(revoked.status(), StatusCode::OK);
    let revoked: serde_json::Value =
        serde_json::from_slice(&to_bytes(revoked.into_body(), 8192).await?)?;
    assert_eq!(revoked["grant"]["status"], "revoked");
    Ok(())
}
