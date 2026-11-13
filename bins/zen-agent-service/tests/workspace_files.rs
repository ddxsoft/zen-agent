use anyhow::Result;
use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    Router,
};
use http::{Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    team_auth::{LoginPoll, TeamAuthService},
    workspace::WorkspaceService,
};
use zen_agent_domain::{
    ActorContext, ExecutionOrigin, ExternalIdentity, OrgRole, TeamUser, UserId,
};
use zen_agent_ports::{IdentityProviderPort, TeamIdentityStorePort};

#[path = "../../../crates/zen-agent-app/tests/support/workspace_legacy.rs"]
mod workspace_legacy;

struct Provider;
#[async_trait]
impl IdentityProviderPort for Provider {
    fn authorization_url(&self, state: &str) -> Result<String> {
        Ok(format!("https://identity.example/?state={state}"))
    }
    async fn exchange_code(&self, code: &str) -> Result<ExternalIdentity> {
        ExternalIdentity::feishu("app", "tenant", code)
    }
}

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    bytes: Vec<u8>,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "zen.example")
        .header("content-length", bytes.len());
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    app.clone()
        .oneshot(request.body(Body::from(bytes)).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn workspace_http_is_authenticated_owned_and_versioned() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("state.db").display()).replace('\\', "/");
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let auth = Arc::new(
        TeamAuthService::new(store.clone(), store.clone(), Some(Arc::new(Provider))).await?,
    );
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let mut tokens = Vec::new();
    let mut workspace_id = String::new();
    let mut actor_a = None;
    for name in ["A", "B"] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: OrgRole::Member,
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
        if name == "A" {
            actor_a = Some(ActorContext::from_verified(
                &user,
                ExecutionOrigin::RemoteHttp,
            ));
            workspace_id = service
                .ensure_default(&ActorContext::from_verified(
                    &user,
                    ExecutionOrigin::RemoteHttp,
                ))
                .await?
                .workspace_id
                .0;
        }
        let start = auth.start("cli", name).await?;
        let browser = auth.browser_binding()?;
        let authorization = auth
            .begin_oauth(&start.user_code, &browser.csrf, &browser.cookie)
            .await?;
        auth.callback(
            authorization.split("state=").nth(1).unwrap(),
            &browser.cookie,
            name,
        )
        .await?;
        let LoginPoll::Token { token, .. } = auth.poll(&start.device_secret).await? else {
            panic!("missing token")
        };
        tokens.push(token);
    }
    let session = service
        .create_session(actor_a.as_ref().unwrap(), None, None)
        .await?;
    let (access, legacy_pool, legacy_record, legacy_bundle) = workspace_legacy::seed(
        &temp.path().join("access.db"),
        &session.session_id.0.to_string(),
    )
    .await?;
    let access = Arc::new(access);
    let app = zen_agent_service::team_auth::router(
        zen_agent_service::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
            .with_resources(store.clone(), access.clone())
            .with_workspace_files(store.clone(), temp.path().join("users"))?,
    );
    let legacy_path = format!(
        "/api/v1/team/document_exports/{}/pdf",
        legacy_record.export_id
    );
    assert_eq!(
        request(&app, "GET", &legacy_path, Some(&tokens[0]), vec![])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    access.backfill_team_ownership(&store).await?;
    let migrated = request(&app, "GET", &legacy_path, Some(&tokens[0]), vec![]).await;
    assert_eq!(migrated.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(migrated.into_body(), 65536).await?.as_ref(),
        legacy_bundle.pdf().as_slice()
    );
    sqlx::query("DELETE FROM document_export_blobs")
        .execute(&legacy_pool)
        .await?;
    let retained = request(&app, "GET", &legacy_path, Some(&tokens[0]), vec![]).await;
    assert_eq!(retained.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(retained.into_body(), 65536).await?.as_ref(),
        legacy_bundle.pdf().as_slice()
    );
    assert_eq!(
        request(&app, "GET", &legacy_path, Some(&tokens[1]), vec![])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let path = format!("/api/v1/workspaces/{workspace_id}/files");
    assert_eq!(
        request(&app, "GET", &path, None, vec![]).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let bytes = vec![42; 16384];
    let response = request(
        &app,
        "POST",
        &format!("{path}?logical_path=report.bin"),
        Some(&tokens[0]),
        bytes.clone(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let meta: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await?)?;
    assert_eq!(meta["version"], 1);
    assert!(meta.get("blob_id").is_none());
    let file = meta["file_id"].as_str().unwrap();
    let content = format!("{path}/{file}/versions/1/content");
    let response = request(&app, "GET", &content, Some(&tokens[0]), vec![]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(response.into_body(), 32768).await?.as_ref(),
        bytes.as_slice()
    );
    assert_eq!(
        request(&app, "GET", &content, Some(&tokens[1]), vec![])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &app,
            "POST",
            &format!("{path}?logical_path=report.bin"),
            Some(&tokens[0]),
            b"conflict".to_vec()
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(
            &app,
            "DELETE",
            &format!("{path}/{file}"),
            Some(&tokens[0]),
            vec![]
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    Ok(())
}
