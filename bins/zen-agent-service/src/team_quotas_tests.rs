use anyhow::Result;
use axum::{
    body::{to_bytes, Body},
    Router,
};
use http::{Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{ActorContext, ExecutionOrigin, OrgRole, TeamUser, UserId};
use zen_agent_ports::TeamIdentityStorePort;

async fn get(router: &Router, token: &str, path: &str) -> Result<(StatusCode, String, String)> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(path)
                .header("host", "zen.example")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    let status = response.status();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    Ok((status, content_type, String::from_utf8(bytes.to_vec())?))
}

#[test]
fn quota_cli_uses_explicit_scope_and_fields() -> Result<()> {
    use clap::Parser;
    use zen_agent_cli::args::{Cli, Command, TeamCommand, TeamQuotaCommand};
    let cli = Cli::try_parse_from([
        "zen",
        "team",
        "quota",
        "set",
        "user",
        "user-id",
        "--daily-token-quota",
        "0",
        "--max-storage-bytes",
        "100",
    ])?;
    assert!(matches!(
        cli.command,
        Some(Command::Team {
            command: TeamCommand::Quota {
                command: TeamQuotaCommand::Set {
                    daily_token_quota: Some(0),
                    max_storage_bytes: Some(100),
                    ..
                }
            },
            ..
        })
    ));
    assert!(Cli::try_parse_from([
        "zen",
        "team",
        "quota",
        "set",
        "user",
        "id",
        "--max-storage-bytes",
        "-1"
    ])
    .is_err());
    Ok(())
}

async fn quota_patch(router: &Router, token: &str, path: &str, json: &str) -> Result<StatusCode> {
    Ok(router
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(path)
                .header("host", "zen.example")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(json.to_owned()))?,
        )
        .await?
        .status())
}

#[tokio::test]
async fn quota_routes_require_current_admin_and_audit_atomic_changes() -> Result<()> {
    use zen_agent_domain::{ProjectId, ProjectRole, TeamProject, TeamUserQuotaPatch};
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("quota-http.db").display()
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
        org_role: OrgRole::Admin,
        ..member.clone()
    };
    let mut tokens = Vec::new();
    for (i, user) in [&member, &admin].into_iter().enumerate() {
        store.create_user(user).await?;
        let token = format!("zen_{:064x}", i + 11);
        sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'quota','cli',9999999999)")
            .bind(zen_agent_app::team_auth::credential_hash(&token)).bind(user.user_id.0.to_string()).execute(&pool).await?;
        tokens.push(token);
    }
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
    let auth = Arc::new(
        zen_agent_app::team_auth::TeamAuthService::new(store.clone(), store.clone(), None).await?,
    );
    let router = crate::team_auth::router(
        crate::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
            .with_workspace_files(store.clone(), temp.path().join("data"))?,
    );
    let path = format!("/api/v1/team/users/{}/quotas", member.user_id.0);
    assert_eq!(
        get(&router, "invalid", &path).await?.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(get(&router, &tokens[0], &path).await?.0, StatusCode::OK);
    let admin_path = format!("/api/v1/team/users/{}/quotas", admin.user_id.0);
    assert_eq!(
        get(&router, &tokens[0], &admin_path).await?.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        quota_patch(&router, &tokens[0], &path, r#"{"max_storage_bytes":10}"#).await?,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        quota_patch(
            &router,
            &tokens[1],
            &path,
            r#"{"daily_token_quota":0,"max_concurrent_sessions":1,"max_storage_bytes":10}"#
        )
        .await?,
        StatusCode::OK
    );
    let view: serde_json::Value = serde_json::from_str(&get(&router, &tokens[0], &path).await?.2)?;
    assert_eq!(view["max_storage_bytes"], 10);
    assert_eq!(view["daily_token_quota"], 0);
    assert_eq!(view["storage_bytes"], 0);
    for invalid in [
        r#"{}"#,
        r#"{"max_storage_bytes":-1}"#,
        r#"{"max_storage_bytes":18446744073709551615}"#,
        r#"{"max_storage_bytes":1,"org_role":"admin"}"#,
    ] {
        assert!(matches!(
            quota_patch(&router, &tokens[1], &path, invalid).await?,
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
        ));
    }
    let project_path = format!("/api/v1/team/projects/{}/quotas", project.0);
    assert_eq!(
        get(&router, &tokens[0], &project_path).await?.0,
        StatusCode::OK
    );
    assert_eq!(
        quota_patch(
            &router,
            &tokens[0],
            &project_path,
            r#"{"max_storage_bytes":20}"#
        )
        .await?,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        quota_patch(
            &router,
            &tokens[1],
            &project_path,
            r#"{"max_storage_bytes":20}"#
        )
        .await?,
        StatusCode::OK
    );
    store
        .remove_project_member(&project, &member.user_id)
        .await?;
    assert_eq!(
        get(&router, &tokens[0], &project_path).await?.0,
        StatusCode::FORBIDDEN
    );
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM team_audit_events WHERE reason_code IN ('team.quota.user_updated','team.quota.project_updated')")
        .fetch_one(&pool).await?;
    assert_eq!(audit, 2);
    sqlx::query("CREATE TRIGGER fail_quota_audit BEFORE INSERT ON team_audit_events WHEN NEW.reason_code='team.quota.user_updated' BEGIN SELECT RAISE(ABORT,'fixture'); END").execute(&pool).await?;
    assert_eq!(
        quota_patch(&router, &tokens[1], &path, r#"{"max_storage_bytes":11}"#).await?,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let view: serde_json::Value = serde_json::from_str(&get(&router, &tokens[0], &path).await?.2)?;
    assert_eq!(
        view["max_storage_bytes"], 10,
        "audit failure must roll back the quota update"
    );
    sqlx::query("DROP TRIGGER fail_quota_audit")
        .execute(&pool)
        .await?;
    let stale_actor = ActorContext::from_verified(&admin, ExecutionOrigin::RemoteHttp);
    sqlx::query("UPDATE team_users SET org_role='member' WHERE user_id=?")
        .bind(admin.user_id.0.to_string())
        .execute(&pool)
        .await?;
    assert!(store
        .set_user_quotas(
            &stale_actor,
            &member.user_id,
            &TeamUserQuotaPatch {
                max_storage_bytes: Some(99),
                ..Default::default()
            },
            u64::MAX
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("team.quota.forbidden"));
    assert_eq!(
        quota_patch(&router, &tokens[1], &path, r#"{"max_storage_bytes":99}"#).await?,
        StatusCode::FORBIDDEN
    );
    Ok(())
}
