use anyhow::Result;
use axum::{
    body::{to_bytes, Body},
    Router,
};
use http::{Request, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ActorContext, ExecutionOrigin, OrgRole, TeamAuditEvent, TeamAuditQuery, TeamUser, UserId,
};
use zen_agent_ports::{TeamAuditPort, TeamIdentityStorePort};

#[test]
fn cli_export_output_path_preserves_global_rendering_options() -> Result<()> {
    use clap::Parser;
    use zen_agent_cli::args::{Cli, Command, TeamAuditCommand, TeamCommand};
    let cli = Cli::try_parse_from([
        "zen",
        "--output",
        "json",
        "team",
        "audit",
        "export",
        "--format",
        "csv",
        "--output",
        "audit.csv",
    ])?;
    assert!(cli.output.is_some());
    let Some(Command::Team {
        command:
            TeamCommand::Audit {
                command: TeamAuditCommand::Export { format, output, .. },
            },
        ..
    }) = cli.command
    else {
        panic!("team audit export")
    };
    assert_eq!(format, "csv");
    assert_eq!(output, std::path::PathBuf::from("audit.csv"));
    Ok(())
}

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

#[tokio::test]
async fn static_audit_routes_filter_and_stream_sanitized_exports() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("team.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let a = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "Authorization Bearer PRIVATE_DO_NOT_EXPORT".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    let b = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        ..a.clone()
    };
    let admin = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        org_role: OrgRole::Admin,
        ..a.clone()
    };
    let mut tokens = Vec::new();
    for (index, user) in [&a, &b, &admin].into_iter().enumerate() {
        store.create_user(user).await?;
        let token = format!("zen_{:064x}", index + 1);
        sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'test','cli',9999999999)")
            .bind(zen_agent_app::team_auth::credential_hash(&token)).bind(user.user_id.0.to_string()).execute(&pool).await?;
        let actor = ActorContext::from_verified(user, ExecutionOrigin::RemoteHttp);
        let mut event = TeamAuditEvent::new(Some(&actor), "test.operation")?;
        event.tool_name = Some(format!("test.tool_{index}"));
        store.append_detached(&event).await?;
        tokens.push(token);
    }
    let auth = Arc::new(
        zen_agent_app::team_auth::TeamAuthService::new(store.clone(), store.clone(), None).await?,
    );
    let ingress =
        zen_agent_service::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
            .with_workspace_files(store.clone(), temp.path().join("data"))?;
    let router = zen_agent_service::team_auth::router(ingress);
    assert_eq!(
        get(&router, "invalid", "/api/v1/team/audit").await?.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _, body) = get(&router, &tokens[0], "/api/v1/team/audit").await?;
    assert_eq!(
        status,
        StatusCode::OK,
        "static audit route must be reachable: {body}"
    );
    assert!(
        body.contains("test.tool_0")
            && !body.contains("test.tool_1")
            && !body.contains("PRIVATE_DO_NOT_EXPORT")
    );
    assert_eq!(
        get(
            &router,
            &tokens[0],
            "/api/v1/team/audit?actor_scope=OrgAdmin"
        )
        .await?
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, kind, jsonl) = get(
        &router,
        &tokens[2],
        "/api/v1/team/audit/export?format=jsonl&limit=1",
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert!(kind.contains("ndjson"));
    let rows = jsonl
        .lines()
        .map(serde_json::from_str::<serde_json::Value>)
        .collect::<Result<Vec<_>, _>>()?;
    assert!(rows.iter().any(|e| e["tool_name"] == "test.tool_1"));
    assert!(!jsonl.contains("PRIVATE_DO_NOT_EXPORT") && !jsonl.contains(&tokens[0]));
    // Exercise defensive CSV encoding for pre-existing/untrusted display metadata.
    sqlx::query("INSERT INTO team_audit_events(event_id,occurred_at,actor_user_id,origin,tool_name,reason_code) VALUES(?,strftime('%Y-%m-%dT%H:%M:%fZ','now'),?,'user',?,'test.csv')")
        .bind(uuid::Uuid::new_v4().to_string()).bind(a.user_id.0.to_string()).bind(" =SUM(1,2)\"\nline").execute(&pool).await?;
    let (status, kind, csv) = get(
        &router,
        &tokens[0],
        "/api/v1/team/audit/export?format=csv&limit=1",
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "{csv}");
    assert!(kind.starts_with("text/csv"));
    assert!(csv.starts_with("event_id,occurred_at,"));
    assert!(csv.contains("\"' =SUM(1,2)\"\"\nline\""));
    assert!(!csv.contains("test.tool_1"));
    let admin_actor = ActorContext::from_verified(&admin, ExecutionOrigin::RemoteHttp);
    let events = store
        .query_events(&admin_actor, &TeamAuditQuery::default())
        .await?
        .events;
    assert!(events
        .iter()
        .any(|e| e.reason_code.as_deref() == Some("audit.export")
            && e.execution_status.as_deref() == Some("stream_prepared")));
    store.set_user_enabled(&a.user_id, false).await?;
    assert_eq!(
        get(
            &router,
            &tokens[0],
            "/api/v1/team/audit/export?format=jsonl"
        )
        .await?
        .0,
        StatusCode::UNAUTHORIZED
    );
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn last_enabled_admin_survives_concurrent_disable_requests() -> anyhow::Result<()> {
    use zen_agent_ports::TeamGovernanceChange;

    let temp = tempfile::tempdir()?;
    let configured = temp.path().join("state.db");
    let url = format!("sqlite://{}", configured.display()).replace('\\', "/");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &configured,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await?;
    let runtime = zen_agent_adapters::migrate_approval_authority_v0200(&configured)
        .await?
        .database_path;
    let runtime_url = format!("sqlite://{}", runtime.display()).replace('\\', "/");
    let other_process = SqliteRuntimeStateStore::connect(&runtime_url).await?;
    let a = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "A".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    let b = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "B".into(),
        ..a.clone()
    };
    store.create_user(&a).await?;
    let actor = ActorContext::from_verified(&a, ExecutionOrigin::RemoteHttp);
    let disable_a = TeamGovernanceChange::UserEnabled {
        user_id: a.user_id,
        enabled: false,
    };
    let error = store
        .apply_team_governance(&actor, &disable_a)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "team.governance.last_enabled_admin");
    store.create_user(&b).await?;
    let (api, host) = tokio::join!(
        store.apply_team_governance(&actor, &disable_a),
        other_process.set_user_enabled(&b.user_id, false),
    );
    assert_ne!(api.is_ok(), host.is_ok());
    let enabled = store
        .list_users()
        .await?
        .into_iter()
        .filter(|user| {
            user.enabled
                && user.org_role == OrgRole::Admin
                && user.user_id != UserId::local_single_user()
        })
        .count();
    assert_eq!(enabled, 1);
    let disabled_id = if api.is_ok() { a.user_id } else { b.user_id };
    zen_agent_service::team_admin::run(
        &url,
        zen_agent_service::team_admin::TeamAdminCommand::EnableUser {
            user_id: disabled_id.0.to_string(),
        },
    )
    .await?;
    assert!(store.get_user(&disabled_id).await?.unwrap().enabled);
    Ok(())
}
