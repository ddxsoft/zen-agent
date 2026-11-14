use anyhow::Result;
use axum::{
    body::{to_bytes, Body},
    Router,
};
use http::{Request, StatusCode};
use std::sync::Arc;
use tokio_stream::StreamExt;
use tower::ServiceExt;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{TeamIdentityStorePort, TeamLoginStorePort, WorkspaceStorePort};

async fn request(
    router: &Router,
    token: &str,
    method: &str,
    path: &str,
    body: &str,
) -> Result<axum::response::Response> {
    Ok(router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("host", "zen.example")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_owned()))?,
        )
        .await?)
}

#[tokio::test]
async fn governance_routes_preserve_scope_atomicity_and_revoke_download_batches() -> Result<()> {
    use clap::Parser;
    use zen_agent_cli::args::Cli;
    Cli::try_parse_from(["zen", "team", "user", "disable", "user-id"])?;
    Cli::try_parse_from([
        "zen",
        "team",
        "project",
        "member",
        "set",
        "project-id",
        "user-id",
        "maintainer",
    ])?;
    assert!(
        Cli::try_parse_from(["zen", "team", "project", "member", "set", "p", "u", "admin"])
            .is_err()
    );

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("governance.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let member = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "member".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    let admin = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "admin".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    store.create_user(&member).await?;
    store.create_user(&admin).await?;
    let tokens = [
        format!("zen_{:064x}", 101),
        format!("zen_{:064x}", 102),
        format!("zen_{:064x}", 103),
    ];
    for (token, user) in [
        (&tokens[0], &member),
        (&tokens[1], &admin),
        (&tokens[2], &member),
    ] {
        sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'test','cli',9999999999)")
            .bind(zen_agent_app::team_auth::credential_hash(token)).bind(user.user_id.0.to_string()).execute(&pool).await?;
    }
    let actor = ActorContext::from_verified(&member, ExecutionOrigin::RemoteHttp);
    let auth = Arc::new(
        zen_agent_app::team_auth::TeamAuthService::new(store.clone(), store.clone(), None).await?,
    );
    let ingress = crate::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
        .with_workspace_files(store.clone(), temp.path().join("data"))?;
    let files = ingress.workspace_files.as_ref().unwrap().clone();
    let private = files.ensure_default(&actor).await?;
    let private_session = files.create_session(&actor, None, None).await?;
    let project = ProjectId(uuid::Uuid::new_v4());
    store
        .create_project(&TeamProject {
            project_id: project,
            name: "project".into(),
            enabled: true,
        })
        .await?;
    store
        .set_project_member(&project, &member.user_id, ProjectRole::Developer)
        .await?;
    let project_workspace = Workspace {
        workspace_id: WorkspaceId(uuid::Uuid::new_v4().to_string()),
        owner_id: member.user_id,
        project_id: Some(project),
        name: "project".into(),
        container_image: String::new(),
        is_default: false,
        archived: false,
    };
    store.create_workspace(&project_workspace).await?;
    let project_session = files
        .create_session(&actor, Some(&project_workspace.workspace_id), None)
        .await?;
    let router = crate::team_auth::router(ingress);
    let user_path = format!("/api/v1/team/users/{}", member.user_id.0);
    let member_path = format!(
        "/api/v1/team/projects/{}/members/{}",
        project.0, member.user_id.0
    );
    assert_eq!(
        request(
            &router,
            "invalid",
            "PATCH",
            &user_path,
            r#"{"enabled":false}"#
        )
        .await?
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(
            &router,
            &tokens[0],
            "PATCH",
            &user_path,
            r#"{"enabled":false}"#
        )
        .await?
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &router,
            &tokens[1],
            "PATCH",
            &user_path,
            r#"{"enabled":false,"org_role":"admin"}"#
        )
        .await?
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        request(
            &router,
            &tokens[1],
            "PUT",
            &member_path,
            r#"{"role":"maintainer"}"#
        )
        .await?
        .status(),
        StatusCode::ACCEPTED
    );
    assert_eq!(
        request(&router, &tokens[1], "DELETE", &member_path, "")
            .await?
            .status(),
        StatusCode::ACCEPTED
    );
    let required: i64 =
        sqlx::query_scalar("SELECT governance_stop_required FROM sessions WHERE session_id=?")
            .bind(project_session.session_id.0.to_string())
            .fetch_one(&pool)
            .await?;
    assert_eq!(required, 1);
    let private_required: i64 =
        sqlx::query_scalar("SELECT governance_stop_required FROM sessions WHERE session_id=?")
            .bind(private_session.session_id.0.to_string())
            .fetch_one(&pool)
            .await?;
    assert_eq!(
        private_required, 0,
        "project removal preserves unrelated private execution"
    );
    assert_eq!(
        request(
            &router,
            &tokens[1],
            "PUT",
            &member_path,
            r#"{"role":"developer"}"#
        )
        .await?
        .status(),
        StatusCode::ACCEPTED
    );
    assert!(store
        .pending_team_stops(100)
        .await?
        .iter()
        .any(|s| s.session_id == project_session.session_id));

    let content = vec![42u8; 1024 * 1024];
    let file = files
        .upload_file(&actor, &private.workspace_id, "large.bin", None, &content)
        .await?;
    let download = format!(
        "/api/v1/workspaces/{}/files/{}/versions/{}/content",
        private.workspace_id.0, file.file_id, file.version
    );
    let response = request(&router, &tokens[0], "GET", &download, "").await?;
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let mut delivered = stream.next().await.unwrap()?.len();
    store
        .revoke_token(
            &zen_agent_app::team_auth::credential_hash(&tokens[0]),
            time::OffsetDateTime::now_utc().unix_timestamp(),
        )
        .await?;
    let mut revoked = false;
    while let Some(batch) = stream.next().await {
        match batch {
            Ok(bytes) => delivered += bytes.len(),
            Err(_) => {
                revoked = true;
                break;
            }
        }
    }
    assert!(
        revoked && delivered < content.len(),
        "an opened download stops after this device is revoked"
    );
    assert!(store.get_user(&member.user_id).await?.unwrap().enabled);
    let other_device = request(&router, &tokens[2], "GET", &download, "").await?;
    assert_eq!(other_device.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(other_device.into_body(), 2 * 1024 * 1024)
            .await?
            .len(),
        content.len()
    );

    sqlx::query("CREATE TRIGGER fail_governance_audit BEFORE INSERT ON team_audit_events WHEN NEW.reason_code='team.user.disabled' BEGIN SELECT RAISE(ABORT,'fixture'); END").execute(&pool).await?;
    assert_eq!(
        request(
            &router,
            &tokens[1],
            "PATCH",
            &user_path,
            r#"{"enabled":false}"#
        )
        .await?
        .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(store.get_user(&member.user_id).await?.unwrap().enabled);
    let required: i64 =
        sqlx::query_scalar("SELECT governance_stop_required FROM sessions WHERE session_id=?")
            .bind(private_session.session_id.0.to_string())
            .fetch_one(&pool)
            .await?;
    assert_eq!(
        required, 0,
        "failed audit rolls back authority and stop markers"
    );
    sqlx::query("DROP TRIGGER fail_governance_audit")
        .execute(&pool)
        .await?;
    let stale_admin = ActorContext::from_verified(&admin, ExecutionOrigin::RemoteHttp);
    sqlx::query("UPDATE team_users SET org_role='member' WHERE user_id=?")
        .bind(admin.user_id.0.to_string())
        .execute(&pool)
        .await?;
    assert!(store
        .apply_team_governance(
            &stale_admin,
            &zen_agent_ports::TeamGovernanceChange::UserEnabled {
                user_id: member.user_id,
                enabled: false
            }
        )
        .await
        .is_err());
    assert_eq!(
        request(&router, &tokens[1], "DELETE", &member_path, "")
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    sqlx::query("UPDATE team_users SET org_role='admin' WHERE user_id=?")
        .bind(admin.user_id.0.to_string())
        .execute(&pool)
        .await?;
    assert_eq!(
        request(
            &router,
            &tokens[1],
            "PATCH",
            &user_path,
            r#"{"enabled":false}"#
        )
        .await?
        .status(),
        StatusCode::ACCEPTED
    );
    assert_eq!(store.pending_team_stops(100).await?.len(), 2);
    Ok(())
}
