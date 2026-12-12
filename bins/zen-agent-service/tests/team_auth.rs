use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::team_auth::{LoginPoll, TeamAuthService};
use zen_agent_domain::{ExecutionOrigin, ExternalIdentity, OrgRole, TeamUser, UserId};
use zen_agent_ports::{IdentityProviderPort, TeamIdentityStorePort};
async fn confirm_fixture_device(auth: &TeamAuthService) -> Result<String> {
    let start = auth.start("cli", "replacement device").await?;
    let browser = auth.browser_binding()?;
    let url = auth
        .begin_oauth(&start.user_code, &browser.csrf, &browser.cookie)
        .await?;
    auth.callback(url.split("state=").nth(1).unwrap(), &browser.cookie, "ok")
        .await?;
    Ok(start.device_secret)
}

async fn login_fixture_device(auth: &TeamAuthService) -> Result<String> {
    let device = confirm_fixture_device(auth).await?;
    let LoginPoll::Token { token, .. } = auth.poll(&device).await? else {
        anyhow::bail!("confirmed device did not issue a token");
    };
    Ok(token)
}

struct Provider;
#[async_trait]
impl IdentityProviderPort for Provider {
    fn authorization_url(&self, state: &str) -> Result<String> {
        Ok(format!("https://provider.example/?state={state}"))
    }
    async fn exchange_code(&self, code: &str) -> Result<ExternalIdentity> {
        anyhow::ensure!(code == "ok", "failed");
        ExternalIdentity::feishu("app", "tenant", "a")
    }
}
#[tokio::test]
async fn device_login_is_bound_single_use_and_revocable() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("auth.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "A".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let identity = ExternalIdentity::feishu("app", "tenant", "a")?;
    store
        .link_identity(
            &user.user_id,
            identity.provider(),
            identity.external_user_id(),
        )
        .await?;
    let auth = TeamAuthService::new(store.clone(), store.clone(), Some(Arc::new(Provider))).await?;
    let start = auth.start("cli", "laptop").await?;
    assert_eq!(start.interval, 5);
    assert_eq!(start.expires_in, 300);
    assert!(matches!(
        auth.poll(&start.device_secret).await?,
        LoginPoll::Pending
    ));
    assert!(matches!(
        auth.poll(&start.device_secret).await?,
        LoginPoll::SlowDown
    ));
    let browser = auth.browser_binding()?;
    assert!(auth
        .begin_oauth(&start.user_code, &browser.csrf, "wrong")
        .await
        .is_err());
    let url = auth
        .begin_oauth(&start.user_code, &browser.csrf, &browser.cookie)
        .await?;
    let state = url.split("state=").nth(1).unwrap();
    assert!(auth.callback(state, "wrong", "ok").await.is_err());
    auth.callback(state, &browser.cookie, "ok").await?;
    assert!(auth.callback(state, &browser.cookie, "ok").await.is_err());
    // Advance the persisted poll deadline, without sleeping or weakening production defaults.
    sqlx::query("UPDATE team_login_requests SET next_poll_at=0")
        .execute(&pool)
        .await?;
    let LoginPoll::Token { token, .. } = auth.poll(&start.device_secret).await? else {
        panic!("missing token")
    };
    let actor = auth
        .authenticate(&token, ExecutionOrigin::RemoteHttp)
        .await?;
    assert_eq!(actor.user_id(), user.user_id);
    assert!(auth.poll(&start.device_secret).await.is_err());
    for invalid in ["", "fake", "Bearer x"] {
        assert!(auth
            .authenticate(invalid, ExecutionOrigin::RemoteHttp)
            .await
            .is_err());
    }
    let pending_device = confirm_fixture_device(&auth).await?;
    store.set_user_enabled(&user.user_id, false).await?;
    assert!(auth
        .authenticate(&token, ExecutionOrigin::RemoteHttp)
        .await
        .is_err());
    store.set_user_enabled(&user.user_id, true).await?;
    assert!(auth
        .authenticate(&token, ExecutionOrigin::RemoteHttp)
        .await
        .is_err());
    assert!(auth.poll(&pending_device).await.is_err());
    let token = login_fixture_device(&auth).await?;
    assert!(auth
        .authenticate(&token, ExecutionOrigin::RemoteHttp)
        .await
        .is_ok());
    sqlx::query("UPDATE team_api_tokens SET expires_at=0")
        .execute(&pool)
        .await?;
    assert!(auth
        .authenticate(&token, ExecutionOrigin::RemoteHttp)
        .await
        .is_err());
    sqlx::query("UPDATE team_api_tokens SET expires_at=9999999999")
        .execute(&pool)
        .await?;
    auth.revoke(&token).await?;
    assert!(auth
        .authenticate(&token, ExecutionOrigin::RemoteHttp)
        .await
        .is_err());
    // A consumed state is never retried even if exchanging its code fails.
    let failed = auth.start("cli", "failed").await?;
    let binding = auth.browser_binding()?;
    let url = auth
        .begin_oauth(&failed.user_code, &binding.csrf, &binding.cookie)
        .await?;
    let state = url.split("state=").nth(1).unwrap();
    assert!(auth
        .callback(state, &binding.cookie, "bad-code")
        .await
        .is_err());
    assert!(auth.callback(state, &binding.cookie, "ok").await.is_err());
    assert!(matches!(
        auth.poll(&failed.device_secret).await?,
        LoginPoll::Pending
    ));
    sqlx::query("UPDATE team_login_requests SET expires_at=0")
        .execute(&pool)
        .await?;
    assert!(auth.poll(&failed.device_secret).await.is_err());
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('team_login_requests')")
            .fetch_all(&pool)
            .await?;
    assert!(!columns
        .iter()
        .any(|c| c == "config_hash" || c == "state_consumed"));
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn local_legacy_ownership_is_idempotent_and_team_rejected() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("legacy.db");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await?;
    sqlx::query("CREATE TABLE sessions(session_id TEXT PRIMARY KEY,workspace_id TEXT,lifecycle_state TEXT,created_at TEXT,updated_at TEXT,authorization_root TEXT,working_directory TEXT)")
        .execute(&pool)
        .await?;
    // Pre-M1 databases already have `memories` but no owner column: the local
    // upgrade runs before the base schema, so it must not index a column that
    // has not been added yet.
    sqlx::query("CREATE TABLE memories(memory_id TEXT PRIMARY KEY,workspace_id TEXT,scope TEXT NOT NULL,session_id TEXT,source_task_id TEXT,title TEXT NOT NULL,content TEXT NOT NULL,created_at TEXT NOT NULL,updated_at TEXT NOT NULL)")
        .execute(&pool)
        .await?;
    let session_id = uuid::Uuid::new_v4();
    sqlx::query("INSERT INTO sessions VALUES(?,'old-workspace','IDLE','2026-11-12T00:00:00Z','2026-11-12T00:00:00Z',?,?)")
        .bind(session_id.to_string()).bind(temp.path().to_string_lossy().as_ref()).bind(temp.path().to_string_lossy().as_ref()).execute(&pool)
        .await?;
    assert!(
        SqliteRuntimeStateStore::prepare_session_ownership(&path, false)
            .await
            .is_err()
    );
    assert_eq!(
        SqliteRuntimeStateStore::prepare_session_ownership(&path, true).await?,
        1
    );
    assert_eq!(
        SqliteRuntimeStateStore::prepare_session_ownership(&path, true).await?,
        0
    );
    assert!(
        SqliteRuntimeStateStore::prepare_session_ownership(&path, false)
            .await
            .is_err()
    );
    let owner: String = sqlx::query_scalar("SELECT owner_id FROM sessions")
        .fetch_one(&pool)
        .await?;
    assert_eq!(owner, uuid::Uuid::nil().to_string());
    pool.close().await;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &path,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await?;
    let session = zen_agent_ports::SessionStorePort::get_session(
        &store,
        &zen_agent_domain::SessionId(session_id),
    )
    .await?
    .unwrap();
    assert_eq!(session.owner_id, UserId::local_single_user());
    assert_eq!(
        SqliteRuntimeStateStore::prepare_session_ownership(&path, true).await?,
        0
    );
    assert!(
        SqliteRuntimeStateStore::prepare_session_ownership(&path, false)
            .await
            .is_err()
    );
    Ok(())
}

async fn http_request(
    router: axum::Router,
    method: &str,
    path: &str,
    body: &str,
    extra: &[(&str, &str)],
) -> axum::response::Response {
    use tower::ServiceExt;
    let mut request = http::Request::builder()
        .method(method)
        .uri(path)
        .header("host", "zen.example");
    for (k, v) in extra {
        request = request.header(*k, *v);
    }
    router
        .oneshot(
            request
                .body(axum::body::Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap()
}
async fn json_response(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}
#[tokio::test]
async fn http_login_routes_are_bound_and_default_deny() -> Result<()> {
    use zen_agent_service::team_auth::{router, TeamIngress};
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "A".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let identity = ExternalIdentity::feishu("app", "tenant", "a")?;
    store
        .link_identity(
            &user.user_id,
            identity.provider(),
            identity.external_user_id(),
        )
        .await?;
    let auth = Arc::new(
        TeamAuthService::new(store.clone(), store.clone(), Some(Arc::new(Provider))).await?,
    );
    let app = router(TeamIngress::new(auth.clone(), "https://zen.example", None)?);
    let start = json_response(
        http_request(
            app.clone(),
            "POST",
            "/auth/device/start",
            r#"{"device_kind":"cli","label":"dev <b>x</b>"}"#,
            &[("content-type", "application/json")],
        )
        .await,
    )
    .await;
    let device = start["device_secret"].as_str().unwrap();
    let code = start["user_code"].as_str().unwrap();
    let response = http_request(app.clone(), "GET", "/auth/device", "", &[]).await;
    assert_eq!(response.status(), 200);
    let cookie = response.headers()["set-cookie"].to_str()?.to_owned();
    assert!(
        cookie.contains("Secure") && cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax")
    );
    assert_eq!(response.headers()["cache-control"], "no-store");
    let bytes = axum::body::to_bytes(response.into_body(), 65536).await?;
    let html = std::str::from_utf8(&bytes)?;
    let csrf = html
        .split("name=csrf value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let form = format!("user_code={code}&csrf={csrf}");
    let headers = [
        ("content-type", "application/x-www-form-urlencoded"),
        ("origin", "https://zen.example"),
        ("cookie", cookie),
    ];
    assert_eq!(
        http_request(app.clone(), "POST", "/auth/device", &form, &headers[..2])
            .await
            .status(),
        400
    );
    // First submit shows which device is being authorized; nothing is bound yet.
    let response = http_request(app.clone(), "POST", "/auth/device", &form, &headers).await;
    assert_eq!(response.status(), 200);
    assert!(response.headers().get("location").is_none());
    let bytes = axum::body::to_bytes(response.into_body(), 65536).await?;
    let consent = std::str::from_utf8(&bytes)?;
    assert!(consent.contains("cli"));
    assert!(consent.contains("&lt;b&gt;x&lt;/b&gt;"));
    assert!(!consent.contains("<b>x</b>"));
    assert!(consent.contains("authorize"));
    // Only the explicit second submit binds state and leaves for the provider.
    let response = http_request(
        app.clone(),
        "POST",
        "/auth/device",
        &format!("{form}&authorize=1"),
        &headers,
    )
    .await;
    assert_eq!(response.status(), 303);
    let location = url::Url::parse(response.headers()["location"].to_str()?)?;
    let state = location
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1
        .into_owned();
    assert_eq!(
        http_request(
            app.clone(),
            "GET",
            &format!("/auth/feishu/callback?state={state}&code=ok"),
            "",
            &[("cookie", cookie)]
        )
        .await
        .status(),
        200
    );
    assert_eq!(
        http_request(
            app.clone(),
            "GET",
            &format!("/auth/feishu/callback?state={state}&code=ok"),
            "",
            &[("cookie", cookie)]
        )
        .await
        .status(),
        400
    );
    let response = http_request(
        app.clone(),
        "POST",
        "/auth/device/poll",
        &serde_json::json!({"device_secret":device}).to_string(),
        &[("content-type", "application/json")],
    )
    .await;
    let token = json_response(response).await["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let bearer = format!("Bearer {token}");
    assert_eq!(
        json_response(
            http_request(
                app.clone(),
                "GET",
                "/api/v1/me",
                "",
                &[("authorization", &bearer)]
            )
            .await
        )
        .await["user_id"],
        user.user_id.0.to_string()
    );
    for (method, path, headers, status) in [
        ("GET", "/api/v1/me", vec![], 401),
        (
            "GET",
            "/api/v1/me",
            vec![("authorization", "Bearer fake")],
            401,
        ),
        (
            "GET",
            "/api/v1/me?token=secret",
            vec![("authorization", bearer.as_str())],
            403,
        ),
        (
            "GET",
            "/api/v1/me",
            vec![
                ("authorization", bearer.as_str()),
                ("origin", "https://evil.example"),
            ],
            403,
        ),
        (
            "GET",
            "/api/v1/me",
            vec![
                ("authorization", bearer.as_str()),
                ("authorization", bearer.as_str()),
            ],
            401,
        ),
        ("GET", "/auth/device/unknown", vec![], 401),
        ("POST", "/auth/device/start/extra", vec![], 401),
        ("POST", "/auth/device", vec![("cookie", cookie)], 403),
        ("POST", "/health/live", vec![], 401),
    ] {
        assert_eq!(
            http_request(app.clone(), method, path, "", &headers)
                .await
                .status()
                .as_u16(),
            status,
            "{method} {path}"
        );
    }
    let catalog = "/api/v1/skills/catalog";
    assert_eq!(
        http_request(app.clone(), "GET", catalog, "", &[])
            .await
            .status(),
        http::StatusCode::UNAUTHORIZED
    );
    let catalog = http_request(
        app.clone(),
        "GET",
        catalog,
        "",
        &[("authorization", &bearer)],
    )
    .await;
    assert_eq!(catalog.status(), http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json_response(catalog).await["error"], "service_unavailable");

    // These routes are shared by both routers. The remaining Personal paths
    // must still fall back to the Team migration response.
    for literal in include_str!("../../../crates/zen-agent-http/src/lib.rs")
        .split('"')
        .filter(|s| {
            s.starts_with("/api/v1/")
                && !matches!(
                    *s,
                    "/api/v1/me"
                        | "/api/v1/sessions"
                        | "/api/v1/sessions/:id"
                        | "/api/v1/sessions/:id/events"
                        | "/api/v1/skills/catalog"
                        | "/api/v1/skills/usage"
                        | "/api/v1/skills/recommendations"
                        | "/api/v1/sessions/:id/skills"
                        | "/api/v1/sessions/:id/skills/prepare"
                        | "/api/v1/sessions/:id/skills/confirm"
                        | "/api/v1/sessions/:id/skills/:skill_name"
                )
        })
    {
        let path = literal
            .replace(":id", "x")
            .replace(":turn", "x")
            .replace(":page", "1");
        assert_eq!(
            http_request(app.clone(), "GET", &path, "", &[("authorization", &bearer)])
                .await
                .status(),
            403,
            "{path}"
        );
    }
    let in_flight = auth.start("cli", "before restart").await?;
    let old_browser = auth.browser_binding()?;
    let old_url = auth
        .begin_oauth(&in_flight.user_code, &old_browser.csrf, &old_browser.cookie)
        .await?;
    let old_state = old_url.split("state=").nth(1).unwrap();
    let restarted =
        TeamAuthService::new(store.clone(), store.clone(), Some(Arc::new(Provider))).await?;
    assert!(restarted
        .callback(old_state, &old_browser.cookie, "ok")
        .await
        .is_err());
    assert!(restarted.poll(&in_flight.device_secret).await.is_err());
    assert!(restarted
        .authenticate(&token, ExecutionOrigin::RemoteHttp)
        .await
        .is_ok());
    store.set_user_enabled(&user.user_id, false).await?;
    assert_eq!(
        http_request(
            app.clone(),
            "GET",
            "/api/v1/me",
            "",
            &[("authorization", &bearer)]
        )
        .await
        .status(),
        401
    );
    store.set_user_enabled(&user.user_id, true).await?;
    assert_eq!(
        http_request(
            app.clone(),
            "GET",
            "/api/v1/me",
            "",
            &[("authorization", &bearer)]
        )
        .await
        .status(),
        401,
    );
    let bearer = format!("Bearer {}", login_fixture_device(&restarted).await?);
    assert_eq!(
        http_request(
            app.clone(),
            "POST",
            "/auth/token/revoke",
            "",
            &[("authorization", &bearer)]
        )
        .await
        .status(),
        204
    );
    assert_eq!(
        http_request(app, "GET", "/api/v1/me", "", &[("authorization", &bearer)])
            .await
            .status(),
        401
    );
    Ok(())
}
#[tokio::test]
async fn grpc_server_authenticates_all_descriptor_entries() -> Result<()> {
    use prost::Message;
    use zen_agent_proto::control::{
        team_auth_control_client::TeamAuthControlClient, RevokeCurrentTokenRequest,
        TeamWhoAmIReply, TeamWhoAmIRequest,
    };
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.auth.as_mut().unwrap().mode = zen_agent_core::AuthMode::TeamEnforced;
    config.skill_daily_use_ui_enabled = true;
    config.scheduler.enabled = false;
    config.channel_delivery_ticker_enabled = false;
    static ENV: std::sync::Once = std::sync::Once::new();
    ENV.call_once(|| {
        std::env::set_var("T31_APP", "t31-app-secret");
        std::env::set_var("T31_VERIFY", "fixture-token");
        std::env::set_var("T31_BRIDGE", "t31-bridge-secret-at-least-32-bytes");
    });
    let http_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let http_address = http_listener.local_addr()?;
    drop(http_listener);
    config.auth.as_mut().unwrap().listen_address = http_address.to_string();
    let mobile_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let mobile_address = mobile_listener.local_addr()?;
    let access_path = layout.profile_dir.join("unused-access.sqlite3");
    config.mobile_http = Some(zen_agent_service::config::ResolvedMobileHttpConfig {
        listen_address: mobile_address,
        public_base_url: "https://mobile.example".into(),
        identity_file: layout.profile_dir.join("unused-mobile-identity.json"),
        bindings_file: layout.profile_dir.join("unused-mobile-bindings.json"),
        bindings_root: layout.profile_dir.clone(),
        access_database_path: access_path.clone(),
        output_presets_file: None,
        document_delivery: None,
        shutdown_grace_seconds: 1,
    });
    let mobile_fixture = mobile_common::Fixture::new(false, false).await?;
    let mobile_oidc = serde_json::from_slice(&std::fs::read(
        mobile_fixture.layout.profile_dir.join("identity.json"),
    )?)?;
    use zen_agent_ports::mobile_access::IdentityVerifierPort;
    zen_agent_adapters::mobile_access::oidc::OidcVerifier::new(mobile_oidc)?
        .verify_bearer(&mobile_fixture.token)
        .await?;

    config.auth.as_mut().unwrap().channel_bridge_secret_ref = "env:T31_BRIDGE".into();
    let sandbox_root = layout.profile_dir.join("sandbox-runtime");
    std::fs::create_dir_all(&sandbox_root)?;
    #[cfg(windows)]
    {
        let status = std::process::Command::new("icacls")
            .arg(&sandbox_root)
            .arg("/inheritance:d")
            .status()?;
        anyhow::ensure!(status.success(), "icacls /inheritance:d failed");
    }
    let session_metadata = sandbox_root.join("session-image.json");
    std::fs::write(&session_metadata, br#"{"schema":"v1"}"#)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&sandbox_root, std::fs::Permissions::from_mode(0o700))?;
        std::fs::set_permissions(&session_metadata, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::write(
        layout.profile_dir.join("risk-policy.toml"),
        include_str!("../../../packaging/policies/team-risk-policy.toml"),
    )?;
    let cli_path = std::env::current_exe()?;
    config.sandbox = Some(zen_agent_core::SandboxProfileConfig {
        enabled: true,
        security_schema_revision: Some("v0.20.0-m2".into()),
        fallback: zen_agent_core::SandboxFallbackProfile::Deny,
        routing: zen_agent_core::SandboxRoutingProfileConfig {
            local_interactive: zen_agent_core::SandboxRouteProfile::NativePreferred,
            acp: zen_agent_core::SandboxRouteProfile::NativePreferred,
            channel: zen_agent_core::SandboxRouteProfile::DockerRequired,
            scheduler: zen_agent_core::SandboxRouteProfile::DockerRequired,
            untrusted_extension: zen_agent_core::SandboxRouteProfile::DockerRequired,
            local_executable: zen_agent_core::SandboxRouteProfile::DockerRequired,
            mcp_stdio: zen_agent_core::SandboxRouteProfile::DockerRequired,
        },
        max_global_sessions: zen_agent_core::DEFAULT_MAX_GLOBAL_SESSIONS,
        docker: Some(zen_agent_core::DockerSandboxProfileConfig {
            enabled: true,
            image: format!("agentos/runner@sha256:{}", "a".repeat(64)),
            pull_policy: zen_agent_core::DockerPullPolicyProfile::Never,
            daemon: zen_agent_core::DockerDaemonProfile::LocalOnly,
            workspace_mount: zen_agent_core::WorkspaceMountProfile::Policy,
            read_only_rootfs: true,
            network: zen_agent_core::NetworkProfile::None,
            memory_mb: 512,
            cpu_millis: 1000,
            pids_limit: 32,
            tmpfs_mb: 64,
            writable_layer_mb: 64,
            scratch_mb: 512,
            output_mb: 64,
            timeout_seconds: 120,
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
            cap_drop_all: true,
            no_new_privileges: true,
            run_as_non_root: true,
            control: zen_agent_core::DockerControlProfileConfig {
                cli_path: cli_path.to_string_lossy().into_owned(),
                cli_trust_root: cli_path.parent().unwrap().to_string_lossy().into_owned(),
                allowed_cli_owners: std::collections::BTreeSet::from(["service-owner".into()]),
                allowed_cli_write_principals: std::collections::BTreeSet::from([
                    "service-owner".into()
                ]),
                allowed_cli_versions: std::collections::BTreeSet::from(["27.3.1".into()]),
                cli_sha256: None,
                endpoint: "unix:///var/run/docker.sock".into(),
                allowed_endpoint_owners: std::collections::BTreeSet::from(["service-owner".into()]),
                windows_pipe_servers: Vec::new(),
                control_timeout_seconds: 15,
            },
            image_identity: zen_agent_core::DockerImageIdentityProfileConfig {
                platform: "linux/amd64".into(),
                index_digest: None,
                manifest_digest: format!("sha256:{}", "a".repeat(64)),
                config_digest: format!("sha256:{}", "c".repeat(64)),
                metadata_path: session_metadata.to_string_lossy().into_owned(),
                metadata_sha256: "d".repeat(64),
            },
            container_identity: zen_agent_core::DockerContainerIdentityProfileConfig {
                uid: 65532,
                gid: 65532,
            },
            inode_limits: zen_agent_core::DockerInodeLimitProfileConfig {
                tmpfs: 4096,
                scratch: 4096,
                output: 1024,
            },
            snapshot_max_entries: 10_000,
        }),
        windows_native: None,
        linux_native: None,
        host_elevation: None,
    });
    config.approval = Some(serde_json::from_value(serde_json::json!({
        "enabled": true,
        "preset": "supervised",
        "request_ttl_seconds": 600,
        "default_decision_on_timeout": "deny",
        "allowed_scopes": ["once", "session"],
        "session_grant_ttl_seconds": 28800,
        "exact_rule_grant_ttl_seconds": 86400,
        "require_execution_audit": true,
        "background_without_operator": "deny",
        "risk_rules": {
            "read": "allow",
            "workspace_write": "approve",
            "process_execute": "approve",
            "network": "approve_once",
            "install": "approve_once",
            "destructive": "approve_once",
            "credential_access": "deny",
            "host_elevation": "approve_once"
        }
    }))?);
    config.feishu = Some(zen_agent_core::FeishuProfileConfig {
        app_id: "app".into(),
        tenant_key: "tenant".into(),
        app_secret_ref: "env:T31_APP".into(),
        verification_token_ref: "env:T31_VERIFY".into(),
        encrypt_key_ref: None,
        callback_public_url: "https://zen.example/webhook/feishu".into(),
        webhook_listen_addr: "127.0.0.1:8088".into(),
        login: Some(zen_agent_core::FeishuLoginProfileConfig {
            redirect_uri: "https://zen.example/auth/feishu/callback".into(),
        }),
    });
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &layout.state_db_path,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await?;
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "Network user".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let runtime_path = zen_agent_adapters::migrate_approval_authority_v0200(&layout.state_db_path)
        .await?
        .database_path;
    let url = format!(
        "sqlite://{}",
        runtime_path.to_string_lossy().replace('\\', "/")
    );
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let admin = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "Admin".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    store.create_user(&admin).await?;
    let admin_token = format!("zen_{}", "b".repeat(64));
    sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'admin','cli',9999999999)").bind(zen_agent_app::team_auth::credential_hash(&admin_token)).bind(admin.user_id.0.to_string()).execute(&pool).await?;
    let token = format!("zen_{}", "a".repeat(64));
    let hash = zen_agent_app::team_auth::credential_hash(&token);
    sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'network','cli',9999999999)").bind(&hash).bind(user.user_id.0.to_string()).execute(&pool).await?;
    assert!(sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'duplicate','cli',9999999999)").bind(&hash).bind(user.user_id.0.to_string()).execute(&pool).await.is_err());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(zen_agent_service::run_with_listener_config_shutdown(
        listener,
        config.clone(),
        async {
            let _ = stopped.await;
        },
    ));
    let channel = tonic::transport::Endpoint::from_shared(endpoint)?
        .connect()
        .await?;
    let mut client = TeamAuthControlClient::new(channel.clone());
    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let http_base = format!("http://{http_address}");
    let ready: serde_json::Value = {
        let mut attempt = 0;
        loop {
            if task.is_finished() {
                task.await??;
                anyhow::bail!("service task exited before HTTP ingress became ready");
            }
            match http_client
                .get(format!("{http_base}/health/ready"))
                .header("host", "zen.example")
                .send()
                .await
            {
                Ok(resp) => break resp.error_for_status()?.json().await?,
                Err(err) if attempt < 100 => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    let _ = err;
                }
                Err(err) => return Err(err.into()),
            }
        }
    };
    assert_eq!(ready["data_ready"], true);

    let execution = http_client
        .get(format!("{http_base}/health/execution"))
        .header("host", "zen.example")
        .send()
        .await?;
    assert_eq!(execution.status(), http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        execution.json::<serde_json::Value>().await?["execution_available"],
        false
    );

    assert_eq!(
        http_client
            .get(format!("{http_base}/health/live"))
            .header("host", "zen.example")
            .send()
            .await?
            .status(),
        200
    );
    assert_eq!(
        http_client
            .get(format!("{http_base}/api/v1/me"))
            .header("host", "zen.example")
            .send()
            .await?
            .status(),
        401
    );
    let who = http_client
        .get(format!("{http_base}/api/v1/me"))
        .header("host", "zen.example")
        .bearer_auth(&token)
        .send()
        .await?
        .error_for_status()?
        .json::<serde_json::Value>()
        .await?;
    assert_eq!(
        who,
        serde_json::json!({
            "user_id": user.user_id.0.to_string(),
            "display_name": "Network user",
            "org_role": "member"
        })
    );
    assert!(
        !access_path.exists(),
        "Team startup must not create a Mobile store"
    );
    drop(mobile_listener);
    let _unclaimed_mobile_address = tokio::net::TcpListener::bind(mobile_address).await?;
    let legacy_me = http_client
        .get(format!("{http_base}/api/v1/me"))
        .header("host", "zen.example")
        .bearer_auth(&mobile_fixture.token)
        .send()
        .await?;
    assert_eq!(legacy_me.status(), http::StatusCode::UNAUTHORIZED);
    assert_eq!(
        legacy_me.json::<serde_json::Value>().await?["error"],
        "invalid_token"
    );
    let mobile_only = http_client
        .get(format!("{http_base}/api/v1/capabilities"))
        .header("host", "zen.example")
        .bearer_auth(&token)
        .send()
        .await?;
    assert_eq!(mobile_only.status(), http::StatusCode::FORBIDDEN);
    assert_eq!(
        mobile_only.json::<serde_json::Value>().await?["error"],
        "team.migration_required"
    );
    let login = client
        .start_device_login(zen_agent_proto::control::StartDeviceLoginRequest {
            device_kind: "cli".into(),
            label: "network".into(),
        })
        .await?
        .into_inner();
    assert_eq!(login.verification_uri, "https://zen.example/auth/device");
    assert_eq!(
        client
            .poll_device_login(zen_agent_proto::control::PollDeviceLoginRequest {
                device_secret: login.device_secret
            })
            .await?
            .into_inner()
            .status,
        "authorization_pending"
    );
    let mut health =
        zen_agent_proto::control::health_control_client::HealthControlClient::new(channel.clone());
    health
        .check(zen_agent_proto::control::HealthCheckRequest {})
        .await?;
    let descriptor = prost_types::FileDescriptorSet::decode(zen_agent_proto::FILE_DESCRIPTOR_SET)?;
    let exempt = [
        "/zenagent.control.v1.HealthControl/Check",
        "/zenagent.control.v1.TeamAuthControl/StartDeviceLogin",
        "/zenagent.control.v1.TeamAuthControl/PollDeviceLogin",
    ];
    let mut count = 0;
    for file in descriptor.file {
        for service in file.service {
            for method in service.method {
                let path = format!(
                    "/{}.{} /{}",
                    file.package.as_deref().unwrap(),
                    service.name.as_deref().unwrap(),
                    method.name.as_deref().unwrap()
                )
                .replace(" ", "");
                if exempt.contains(&path.as_str()) {
                    continue;
                }
                let mut grpc = tonic::client::Grpc::new(channel.clone());
                grpc.ready().await?;
                let result: std::result::Result<tonic::Response<TeamWhoAmIReply>, tonic::Status> =
                    grpc.unary(
                        tonic::Request::new(TeamWhoAmIRequest {}),
                        http::uri::PathAndQuery::try_from(path.clone())?,
                        tonic::codec::ProstCodec::default(),
                    )
                    .await;
                assert_eq!(
                    result.unwrap_err().code(),
                    tonic::Code::Unauthenticated,
                    "{path}"
                );
                count += 1;
            }
        }
    }
    assert!(count > 100);
    let make_request = || {
        let mut r = tonic::Request::new(TeamWhoAmIRequest {});
        r.metadata_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        r
    };
    assert_eq!(
        client.who_am_i(make_request()).await?.into_inner().user_id,
        user.user_id.0.to_string()
    );
    for credential in [None, Some("Bearer fake")] {
        let mut request = tonic::Request::new(TeamWhoAmIRequest {});
        if let Some(value) = credential {
            request
                .metadata_mut()
                .insert("authorization", value.parse()?);
        }
        assert_eq!(
            client.who_am_i(request).await.unwrap_err().code(),
            tonic::Code::Unauthenticated
        );
    }
    for sql in [
        "UPDATE team_api_tokens SET expires_at=0",
        "UPDATE team_api_tokens SET expires_at=9999999999,revoked_at=1",
    ] {
        sqlx::query(sql).execute(&pool).await?;
        assert_eq!(
            client.who_am_i(make_request()).await.unwrap_err().code(),
            tonic::Code::Unauthenticated
        );
    }
    sqlx::query("UPDATE team_api_tokens SET revoked_at=NULL")
        .execute(&pool)
        .await?;
    store.set_user_enabled(&user.user_id, false).await?;
    assert_eq!(
        client.who_am_i(make_request()).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    store.set_user_enabled(&user.user_id, true).await?;
    assert_eq!(
        client.who_am_i(make_request()).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    let token = format!("zen_{}", "c".repeat(64));
    sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'new device','cli',9999999999)")
        .bind(zen_agent_app::team_auth::credential_hash(&token))
        .bind(user.user_id.0.to_string()).execute(&pool).await?;
    let make_request = || {
        let mut request = tonic::Request::new(TeamWhoAmIRequest {});
        request
            .metadata_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        request
    };
    let mut session = zen_agent_proto::control::session_control_client::SessionControlClient::new(
        channel.clone(),
    );
    let mut request = tonic::Request::new(zen_agent_proto::control::ListSessionsRequest::default());
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse()?);
    assert!(session
        .list_sessions(request)
        .await?
        .into_inner()
        .items
        .is_empty());
    fn authenticated<T>(value: T, token: &str) -> tonic::Request<T> {
        let mut request = tonic::Request::new(value);
        request
            .metadata_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        request
    }
    let mut providers =
        zen_agent_proto::control::provider_control_client::ProviderControlClient::new(
            channel.clone(),
        );
    let mut channels = zen_agent_proto::control::channel_control_client::ChannelControlClient::new(
        channel.clone(),
    );
    assert_eq!(
        providers
            .switch_model(authenticated(
                zen_agent_proto::control::SwitchModelRequest {
                    model: "stub".into()
                },
                &token
            ))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::PermissionDenied
    );
    providers
        .switch_model(authenticated(
            zen_agent_proto::control::SwitchModelRequest {
                model: "stub".into(),
            },
            &admin_token,
        ))
        .await?;
    assert_eq!(
        channels
            .set_channel_enabled(authenticated(
                zen_agent_proto::control::SetChannelEnabledRequest {
                    adapter_id: "feishu.default".into(),
                    enabled: false
                },
                &token
            ))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::PermissionDenied
    );
    channels
        .set_channel_enabled(authenticated(
            zen_agent_proto::control::SetChannelEnabledRequest {
                adapter_id: "feishu.default".into(),
                enabled: false,
            },
            &admin_token,
        ))
        .await?;
    // This authorization fixture deliberately uses a non-Docker CLI and synthetic
    // image metadata. StartSession must fail closed on every host, even if a live
    // Docker environment is exported. Real preparation is covered separately by
    // packaging/team/verify-live.sh. Seed an owner session to exercise Get/Watch/
    // Submit/Approve authorization end-to-end against the real server.
    let own = {
        assert_eq!(
            session
                .start_session(authenticated(
                    zen_agent_proto::control::StartSessionRequest::default(),
                    &token,
                ))
                .await
                .unwrap_err()
                .code(),
            tonic::Code::Internal
        );
        let ws = zen_agent_app::workspace::WorkspaceService::new(
            Arc::new(store.clone()),
            config.workspace_root.clone(),
        )?;
        let created = ws
            .create_session(
                &zen_agent_domain::ActorContext::from_verified(
                    &user,
                    zen_agent_domain::ExecutionOrigin::RemoteHttp,
                ),
                None,
                None,
            )
            .await?;
        zen_agent_proto::control::StartSessionReply {
            session_id: created.session_id.0.to_string(),
            lifecycle_state: created.lifecycle_state.as_str().into(),
            workspace_id: created.workspace_id,
            runtime_event_count: 1,
            last_event_type: "SessionStarted".into(),
            authorization_root: created.authorization_root.to_string_lossy().into_owned(),
            working_directory: created.working_directory.to_string_lossy().into_owned(),
        }
    };
    session
        .get_session(authenticated(
            zen_agent_proto::control::GetSessionRequest {
                session_id: own.session_id.clone(),
            },
            &token,
        ))
        .await?;
    assert_eq!(
        session
            .get_session(authenticated(
                zen_agent_proto::control::GetSessionRequest {
                    session_id: own.session_id.clone()
                },
                &admin_token
            ))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::NotFound
    );
    assert_eq!(
        session
            .watch_session_events(authenticated(
                zen_agent_proto::control::WatchSessionEventsRequest {
                    session_id: own.session_id.clone(),
                    ..Default::default()
                },
                &admin_token
            ))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::NotFound
    );
    // Opening execution never turns Admin into the owner of a private Session.
    assert_eq!(
        session
            .submit_prompt(authenticated(
                zen_agent_proto::control::SubmitPromptRequest {
                    subagent_preset: None,
                    session_id: own.session_id.clone(),
                    prompt_text: "T5".into(),
                    ..Default::default()
                },
                &admin_token
            ))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::NotFound
    );
    let mut approvals =
        zen_agent_proto::control::approval_control_client::ApprovalControlClient::new(
            channel.clone(),
        );
    assert_eq!(
        approvals
            .respond_approval(authenticated(
                zen_agent_proto::control::RespondApprovalRequest {
                    approval_request_id: uuid::Uuid::new_v4().to_string(),
                    ..Default::default()
                },
                &token
            ))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::NotFound
    );
    let mut events = session
        .watch_session_events(authenticated(
            zen_agent_proto::control::WatchSessionEventsRequest {
                session_id: own.session_id.clone(),
                ..Default::default()
            },
            &token,
        ))
        .await?
        .into_inner();
    assert!(events.message().await?.is_some());
    drop(events);

    use zen_agent_proto::control::{
        skill_control_client::SkillControlClient, DetachSessionSkillRequest, GetSkillUsageRequest,
        SetSkillPackageStateRequest,
    };
    let mut skills = SkillControlClient::new(channel.clone());
    let usage = GetSkillUsageRequest {
        session_id: Some(own.session_id.clone()),
        ..Default::default()
    };
    assert!(skills
        .get_skill_usage(authenticated(usage.clone(), &token))
        .await?
        .into_inner()
        .snapshot
        .is_some());
    assert_eq!(
        skills
            .get_skill_usage(authenticated(usage, &admin_token))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::NotFound
    );
    let skill_name = "skill.safe-execution";
    use zen_agent_domain::{ActorContext, SessionId, TaskId, TaskLifecycleState, TaskRecord};
    use zen_agent_ports::TaskStorePort;
    use zen_agent_proto::control::{
        ConfirmSkillUseRequest, PrepareSkillUseRequest, RecordExplicitSkillFeedbackRequest,
        SkillFeedbackPolarityKind,
    };
    let owner = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
    let workspaces = zen_agent_app::workspace::WorkspaceService::new(
        Arc::new(store.clone()),
        config.workspace_root.clone(),
    )?;
    let other = workspaces.create_session(&owner, None, None).await?;
    let now = time::OffsetDateTime::now_utc();
    let owned_task = store
        .create_task(TaskRecord {
            task_id: TaskId(uuid::Uuid::new_v4()),
            session_id: SessionId(uuid::Uuid::parse_str(&own.session_id)?),
            turn_id: uuid::Uuid::new_v4().to_string(),
            workspace_id: own.workspace_id.clone(),
            input_text: "Fixture task".into(),
            lifecycle_state: TaskLifecycleState::Completed,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let feedback = RecordExplicitSkillFeedbackRequest {
        workspace_id: own.workspace_id.clone(),
        request_id: "team-skill-feedback".into(),
        stable_skill_name: skill_name.into(),
        lifecycle_version_id: None,
        session_id: None,
        task_id: None,
        choice: SkillFeedbackPolarityKind::Helpful as i32,
        occurred_at: "2026-07-13T00:00:00Z".into(),
    };
    let session_feedback = RecordExplicitSkillFeedbackRequest {
        session_id: Some(own.session_id.clone()),
        ..feedback.clone()
    };
    let task_feedback = RecordExplicitSkillFeedbackRequest {
        task_id: Some(owned_task.task_id.0.to_string()),
        ..feedback.clone()
    };
    for (request, bearer) in [
        (session_feedback.clone(), &admin_token),
        (task_feedback.clone(), &admin_token),
        (
            RecordExplicitSkillFeedbackRequest {
                session_id: Some(other.session_id.0.to_string()),
                ..task_feedback.clone()
            },
            &token,
        ),
        (
            RecordExplicitSkillFeedbackRequest {
                workspace_id: "workspace.unrelated".into(),
                ..session_feedback.clone()
            },
            &token,
        ),
        (
            RecordExplicitSkillFeedbackRequest {
                workspace_id: "workspace.unrelated".into(),
                ..task_feedback.clone()
            },
            &token,
        ),
    ] {
        let denied = skills
            .record_explicit_skill_feedback(authenticated(request, bearer))
            .await
            .expect_err("feedback resource must be owned and match its context");
        assert_eq!(denied.code(), tonic::Code::NotFound);
    }
    for (index, request) in [
        feedback,
        session_feedback,
        task_feedback.clone(),
        RecordExplicitSkillFeedbackRequest {
            session_id: Some(own.session_id.clone()),
            ..task_feedback
        },
    ]
    .into_iter()
    .enumerate()
    {
        let reply = skills
            .record_explicit_skill_feedback(authenticated(
                RecordExplicitSkillFeedbackRequest {
                    request_id: format!("team-skill-feedback-{index}"),
                    ..request
                },
                &token,
            ))
            .await?
            .into_inner();
        assert_eq!(reply.status, "skill.feedback.applied");
        assert_eq!(
            reply.stable_snapshot.unwrap().helpful_count,
            index as u64 + 1
        );
    }

    let review = skills
        .prepare_skill_use(authenticated(
            PrepareSkillUseRequest {
                session_id: own.session_id.clone(),
                skill_name: skill_name.into(),
                operator_source: "operator_api".into(),
            },
            &token,
        ))
        .await?
        .into_inner()
        .snapshot
        .expect("skill review");
    let proposal_id = review.proposal_id.expect("review proposal");
    let expected_revision = review.expected_revision.expect("review revision");
    let confirm = ConfirmSkillUseRequest {
        session_id: own.session_id.clone(),
        skill_name: skill_name.into(),
        proposal_id,
        expected_revision,
        operator_source: "operator_api".into(),
    };
    let confirm_audits = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM team_audit_events
             WHERE actor_user_id = ? AND reason_code = 'skill.session.confirmed'
             AND execution_status = 'completed'",
        )
        .bind(user.user_id.0.to_string())
        .fetch_one(&pool)
    };
    let grpc_confirm = |expected_revision| {
        authenticated(
            ConfirmSkillUseRequest {
                expected_revision,
                ..confirm.clone()
            },
            &token,
        )
    };
    let http_confirm = |confirmation: &ConfirmSkillUseRequest, expected_revision| {
        http_client
            .post(format!(
                "{http_base}/api/v1/sessions/{}/skills/confirm",
                confirmation.session_id
            ))
            .header("host", "zen.example")
            .bearer_auth(&token)
            .json(&serde_json::json!({
                "skill_name": confirmation.skill_name,
                "proposal_id": confirmation.proposal_id,
                "expected_revision": expected_revision,
            }))
    };
    let conflict = skills
        .confirm_skill_use(grpc_confirm(expected_revision + 1))
        .await?
        .into_inner()
        .snapshot
        .expect("conflict response");
    assert_eq!(conflict.outcome, "conflict");
    let conflict = http_confirm(&confirm, expected_revision + 1).send().await?;
    assert_eq!(conflict.status(), http::StatusCode::CONFLICT);
    assert_eq!(confirm_audits().await?, 0);

    let stale_grpc_detach = skills
        .detach_session_skill(authenticated(
            DetachSessionSkillRequest {
                session_id: own.session_id.clone(),
                skill_name: skill_name.into(),
                expected_revision: 1,
                operator_source: "operator_api".into(),
            },
            &token,
        ))
        .await?
        .into_inner()
        .snapshot
        .expect("detach mutation snapshot");
    assert_eq!(stale_grpc_detach.posture, "revision_conflict");
    let stale_detach = http_client
        .delete(format!(
            "{http_base}/api/v1/sessions/{}/skills/{skill_name}?expected_revision=1",
            own.session_id
        ))
        .header("host", "zen.example")
        .bearer_auth(&token)
        .send()
        .await?;
    assert_eq!(stale_detach.status(), http::StatusCode::CONFLICT);
    let conflict: serde_json::Value = stale_detach.json().await?;
    assert_eq!(conflict["posture"], "revision_conflict");
    assert_eq!(conflict["revision"], 0);
    let detach_events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM team_audit_events
         WHERE actor_user_id = ? AND reason_code = 'skill.session.detached'",
    )
    .bind(user.user_id.0.to_string())
    .fetch_one(&pool)
    .await?;
    assert_eq!(detach_events, 0);

    let attached = skills
        .confirm_skill_use(grpc_confirm(expected_revision))
        .await?
        .into_inner()
        .snapshot
        .expect("attachment response");
    assert_eq!(attached.outcome, "attached");
    let replayed: serde_json::Value = http_confirm(&confirm, expected_revision)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(replayed["outcome"], "already_attached");
    assert_eq!(confirm_audits().await?, 1);

    let other_review = skills
        .prepare_skill_use(authenticated(
            PrepareSkillUseRequest {
                session_id: other.session_id.0.to_string(),
                skill_name: skill_name.into(),
                operator_source: "operator_api".into(),
            },
            &token,
        ))
        .await?
        .into_inner()
        .snapshot
        .expect("second skill review");
    let http_attached: serde_json::Value = http_confirm(
        &ConfirmSkillUseRequest {
            session_id: other.session_id.0.to_string(),
            proposal_id: other_review.proposal_id.expect("second review proposal"),
            ..confirm.clone()
        },
        other_review
            .expected_revision
            .expect("second review revision"),
    )
    .send()
    .await?
    .error_for_status()?
    .json()
    .await?;
    assert_eq!(http_attached["outcome"], "attached");
    assert_eq!(confirm_audits().await?, 2);

    let disable = SetSkillPackageStateRequest {
        skill_name: skill_name.into(),
        runtime_state: zen_agent_proto::control::SkillRuntimeStateKind::Disabled as i32,
        disabled_reason: "integration test".into(),
        ..Default::default()
    };
    assert_eq!(
        skills
            .set_skill_package_state(authenticated(disable.clone(), &token))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::PermissionDenied
    );
    let disabled = skills
        .set_skill_package_state(authenticated(disable, &admin_token))
        .await?
        .into_inner();
    assert_eq!(
        disabled.runtime_state(),
        zen_agent_proto::control::SkillRuntimeStateKind::Disabled
    );
    let audit_count = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM team_audit_events
             WHERE actor_user_id = ? AND reason_code = 'skill.package.state_updated'
             AND execution_status = 'completed'",
        )
        .bind(admin.user_id.0.to_string())
        .fetch_one(&pool)
    };
    assert_eq!(audit_count().await?, 1);

    let package_state = format!("{http_base}/api/v1/team/skills/packages/{skill_name}/state");
    let enable = serde_json::json!({"enabled": true});
    let session_cookie = zen_agent_http::team::TEAM_SESSION_COOKIE;
    let browser_request = || {
        http_client
            .post(&package_state)
            .header("host", "zen.example")
            .header("origin", "https://zen.example")
            .header("cookie", format!("{session_cookie}={admin_token}"))
            .json(&enable)
    };
    let denied = browser_request().send().await?;
    assert_eq!(denied.status(), http::StatusCode::FORBIDDEN);
    assert_eq!(
        denied.json::<serde_json::Value>().await?["error"],
        "request_not_permitted"
    );
    let denied = http_client
        .post(&package_state)
        .header("host", "zen.example")
        .bearer_auth(&token)
        .json(&enable)
        .send()
        .await?;
    assert_eq!(denied.status(), http::StatusCode::FORBIDDEN);
    assert_eq!(
        denied.json::<serde_json::Value>().await?["error"],
        "team_admin_required"
    );
    let denied = http_client
        .post(format!(
            "{http_base}/api/v1/sessions/{}/skills/prepare",
            own.session_id
        ))
        .header("host", "zen.example")
        .bearer_auth(&admin_token)
        .json(&serde_json::json!({"skill_name": skill_name}))
        .send()
        .await?;
    assert_eq!(denied.status(), http::StatusCode::NOT_FOUND);
    assert_eq!(audit_count().await?, 1);

    let enabled: serde_json::Value = browser_request()
        .header(zen_agent_http::team::TEAM_WEB_CSRF_HEADER, "web")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(enabled["runtime_state"], "enabled");
    assert_eq!(audit_count().await?, 2);

    let mut bridged = make_request();
    bridged.metadata_mut().remove("authorization");
    bridged.metadata_mut().insert(
        "x-zen-channel-bridge",
        "t31-bridge-secret-at-least-32-bytes".parse()?,
    );
    assert_eq!(
        client.who_am_i(bridged).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    let mut bridge = zen_agent_proto::control::channel_control_client::ChannelControlClient::new(
        channel.clone(),
    );
    let mut request =
        tonic::Request::new(zen_agent_proto::control::ForwardFeishuCallbackRequest::default());
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse()?);
    assert_eq!(
        bridge
            .forward_feishu_callback(request)
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    let mut request = tonic::Request::new(zen_agent_proto::control::ForwardFeishuCallbackRequest {
        adapter_id: "feishu.default".into(),
        body: br#"{"type":"url_verification","token":"fixture-token","challenge":"safe"}"#.to_vec(),
        ..Default::default()
    });
    request.metadata_mut().insert(
        "x-zen-channel-bridge",
        "t31-bridge-secret-at-least-32-bytes".parse()?,
    );
    assert_eq!(
        bridge
            .forward_feishu_callback(request)
            .await?
            .into_inner()
            .http_status,
        200
    );
    let mut request = tonic::Request::new(RevokeCurrentTokenRequest {});
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse()?);
    client.revoke_current_token(request).await?;
    assert_eq!(
        client.who_am_i(make_request()).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    let report = zen_agent_service::inspect_team_open_gate(&config.database_url).await?;
    assert!(report.data_ready(), "{:?}", report.issues);
    store.set_user_enabled(&user.user_id, false).await?;
    let report = zen_agent_service::inspect_team_open_gate(&config.database_url).await?;
    assert!(
        report.data_ready(),
        "disabled member owns valid historical data"
    );
    let _ = stop.send(());
    task.await??;
    zen_agent_service::grpc::ControlPlaneGrpc::new(&config).await?;
    pool.close().await;
    Ok(())
}

mod mobile_common;
#[tokio::test]
async fn retained_http_requires_team_identity_even_for_valid_legacy_oidc() -> Result<()> {
    use zen_agent_ports::mobile_access::IdentityVerifierPort;
    let legacy = mobile_common::Fixture::new(false, false).await?;
    let oidc: zen_agent_adapters::mobile_access::oidc::OidcConfig = serde_json::from_slice(
        &std::fs::read(legacy.layout.profile_dir.join("identity.json"))?,
    )?;
    let verifier = zen_agent_adapters::mobile_access::oidc::OidcVerifier::new(oidc)?;
    verifier.verify_bearer(&legacy.token).await?;
    let runtime_path = legacy.layout.profile_dir.join("team-http.db");
    let url = format!("sqlite://{}", runtime_path.display()).replace('\\', "/");
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let access_path = legacy.layout.profile_dir.join("retained.db");
    let access = Arc::new(
        zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore::connect(&access_path).await?,
    );
    let access_pool = sqlx::SqlitePool::connect(
        &format!("sqlite://{}", access_path.display()).replace('\\', "/"),
    )
    .await?;
    let mut tokens = Vec::new();
    for (name, role) in [
        ("A", OrgRole::Member),
        ("B", OrgRole::Member),
        ("Admin", OrgRole::Admin),
    ] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: role,
            enabled: true,
        };
        store.create_user(&user).await?;
        let token = format!(
            "zen_{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'http','cli',9999999999)").bind(zen_agent_app::team_auth::credential_hash(&token)).bind(user.user_id.0.to_string()).execute(&pool).await?;
        tokens.push((user.user_id, format!("Bearer {token}")));
    }
    let artifact = zen_agent_domain::mobile_access::Artifact {
        id: "known-id".into(),
        owner: legacy.principal().owner,
        source_result_id: "receipt".into(),
        binding_id: "fixture".into(),
        title: None,
        content: zen_agent_domain::mobile_access::VerifiedToolResult {
            payload: serde_json::json!({"private":"B"}),
            schema_digest: "digest".into(),
            binding_revision: "1".into(),
            mcp_bytes: 1,
            executor_bytes: 1,
        },
        input_digest: "input".into(),
        created_at: time::OffsetDateTime::now_utc(),
    };
    use sha2::Digest;
    let hash = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&artifact.owner)?)
    );
    sqlx::query("INSERT INTO artifacts(owner,id,source_result_id,kind,body,user_id) VALUES(?,?,?,'fixture',?,?)").bind(hash).bind(&artifact.id).bind(&artifact.source_result_id).bind(serde_json::to_string(&artifact)?).bind(tokens[1].0.0.to_string()).execute(&access_pool).await?;
    let auth = Arc::new(TeamAuthService::new(store.clone(), store.clone(), None).await?);
    let router = zen_agent_service::team_auth::router(
        zen_agent_service::team_auth::TeamIngress::new(auth, "https://zen.example", None)?
            .with_resources(store, access),
    );
    for (index, (_, token)) in tokens.iter().enumerate() {
        let response = http_request(
            router.clone(),
            "GET",
            "/api/v1/team/artifacts/known-id",
            "",
            &[("authorization", token)],
        )
        .await;
        assert_eq!(response.status(), if index == 1 { 200 } else { 404 });
        let body = json_response(response).await;
        if index == 1 {
            assert!(body.get("owner").is_none());
            assert_eq!(body["content"]["payload"]["private"], "B");
        } else {
            assert_eq!(body["error"], "resource_not_found");
            assert_eq!(body["message"], "resource_not_found");
            assert_eq!(body["retryable"], false);
        }
    }
    for path in [
        "/api/v1/team/artifacts/known-id",
        "/api/v1/team/document_exports/known-id/pdf",
        "/api/v1/artifacts/known-id",
    ] {
        assert_eq!(
            http_request(
                router.clone(),
                "GET",
                path,
                "",
                &[("authorization", &format!("Bearer {}", legacy.token))]
            )
            .await
            .status(),
            401
        );
    }
    pool.close().await;
    access_pool.close().await;
    Ok(())
}

#[test]
fn m3_t51_startup_mode_matrix_rejects_unsupported_combinations() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let base = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;

    // 1. Missing auth.mode must fail closed.
    let mut missing_auth = base.clone();
    missing_auth.auth = None;
    let err = zen_agent_service::team_auth::team_mode(&missing_auth)
        .expect_err("missing auth.mode must be rejected");
    assert!(
        err.to_string()
            .contains("auth.mode must be explicitly configured"),
        "unexpected error: {err}"
    );

    // 2. Non-loopback bind address must fail closed.
    let mut non_loopback = base.clone();
    non_loopback.bind_address = "0.0.0.0:50051".parse()?;
    let err = zen_agent_service::team_auth::team_mode(&non_loopback)
        .expect_err("non-loopback bind address must be rejected");
    assert!(
        err.to_string()
            .contains("service requires protected loopback transport"),
        "unexpected error: {err}"
    );

    // 3. LocalDevSingleUser + Feishu must fail closed.
    let mut single_user_feishu = base.clone();
    single_user_feishu.auth = Some(zen_agent_core::AuthProfileConfig {
        mode: zen_agent_core::AuthMode::LocalDevSingleUser,
        channel_bridge_secret_ref: String::new(),
        listen_address: "127.0.0.1:8787".to_owned(),
        public_origin: None,
    });
    single_user_feishu.feishu = Some(zen_agent_core::FeishuProfileConfig {
        app_id: "cli_test".to_owned(),
        tenant_key: "tenant_test".to_owned(),
        app_secret_ref: "feishu:secret".to_owned(),
        verification_token_ref: "feishu:verify".to_owned(),
        encrypt_key_ref: None,
        callback_public_url: "https://team.example/auth/feishu/callback".to_owned(),
        webhook_listen_addr: "127.0.0.1:8788".to_owned(),
        login: None,
    });
    let err = zen_agent_service::team_auth::team_mode(&single_user_feishu)
        .expect_err("LocalDevSingleUser + Feishu must be rejected");
    assert!(
        err.to_string().contains("Feishu requires team_enforced"),
        "unexpected error: {err}"
    );

    // 4. LocalDevSingleUser without Feishu returns Ok(false); TeamEnforced returns Ok(true).
    let mut single_user = base.clone();
    single_user.auth = Some(zen_agent_core::AuthProfileConfig {
        mode: zen_agent_core::AuthMode::LocalDevSingleUser,
        channel_bridge_secret_ref: String::new(),
        listen_address: "127.0.0.1:8787".to_owned(),
        public_origin: None,
    });
    single_user.feishu = None;
    assert!(!zen_agent_service::team_auth::team_mode(&single_user)?);

    let mut team_enforced = base;
    team_enforced.auth = Some(zen_agent_core::AuthProfileConfig {
        mode: zen_agent_core::AuthMode::TeamEnforced,
        channel_bridge_secret_ref: String::new(),
        listen_address: "127.0.0.1:8787".to_owned(),
        public_origin: None,
    });
    assert!(zen_agent_service::team_auth::team_mode(&team_enforced)?);
    Ok(())
}

#[tokio::test]
async fn team_ingress_uses_public_origin_without_feishu_config() -> Result<()> {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("auth.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let ingress = zen_agent_service::team_auth::TeamIngress::authentication_only_with_origin(
        None,
        Some("https://zen.internal.example.com"),
        store,
        None,
    )
    .await?;
    assert!(ingress.team_enforced());
    assert_eq!(ingress.origin(), "https://zen.internal.example.com");

    let app = zen_agent_service::team_auth::router(ingress);
    let ok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health/live")
                .header("host", "zen.internal.example.com")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(ok.status(), StatusCode::OK);

    let wrong_host = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health/live")
                .header("host", "localhost")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(wrong_host.status(), StatusCode::FORBIDDEN);

    let feishu = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/device/start")
                .header("host", "zen.internal.example.com")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"device_kind":"web","label":"browser"}"#))?,
        )
        .await?;
    assert_eq!(feishu.status(), StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn team_admin_issue_and_revoke_pairing_code() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("admin_pairing.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let admin = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Root Admin".into(),
            org_role: OrgRole::Admin,
            enabled: true,
        })
        .await?;

    zen_agent_service::team_admin::run(
        &url,
        zen_agent_service::team_admin::TeamAdminCommand::IssuePairingCode {
            user_id: admin.user_id.0.to_string(),
            device_kind: Some("web".into()),
            label: "Bootstrap Browser".into(),
            ttl_secs: 600,
        },
    )
    .await?;

    let auth = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let listed = auth.list_pairing_codes(admin.user_id, 10).await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].allowed_device_kind.as_deref(), Some("web"));
    assert_eq!(listed[0].label, "Bootstrap Browser");
    assert!(listed[0].revoked_at.is_none());

    zen_agent_service::team_admin::run(
        &url,
        zen_agent_service::team_admin::TeamAdminCommand::RevokePairingCode {
            pairing_id: listed[0].pairing_id.clone(),
        },
    )
    .await?;

    let after = auth.list_pairing_codes(admin.user_id, 10).await?;
    assert!(after[0].revoked_at.is_some());
    Ok(())
}

#[tokio::test]
async fn admin_pairing_code_endpoints_enforce_role_and_manage_lifecycle() -> Result<()> {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("admin_http_pairing.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let admin = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Admin".into(),
            org_role: OrgRole::Admin,
            enabled: true,
        })
        .await?;
    let member = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Member".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;

    let bootstrap = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let admin_seed = bootstrap
        .issue_pairing_code(admin.user_id, None, Some("cli"), "admin-cli", Some(300))
        .await?;
    let admin_token = bootstrap
        .redeem_pairing_code(&admin_seed.pairing_code, "cli", "admin-cli")
        .await?
        .token;
    let member_seed = bootstrap
        .issue_pairing_code(member.user_id, None, Some("cli"), "member-cli", Some(300))
        .await?;
    let member_token = bootstrap
        .redeem_pairing_code(&member_seed.pairing_code, "cli", "member-cli")
        .await?
        .token;

    let ingress = zen_agent_service::team_auth::TeamIngress::authentication_only_with_origin(
        None,
        Some("https://zen.internal.example.com"),
        store,
        None,
    )
    .await?;
    let app = zen_agent_service::team_auth::router(ingress);

    // Non-admin member must be forbidden from issuing or listing pairing codes
    let forbidden_post = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/team/users/{}/pairing-codes",
                    member.user_id.0
                ))
                .header("host", "zen.internal.example.com")
                .header("authorization", format!("Bearer {member_token}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"device_kind":"mobile","label":"My Phone"}"#))?,
        )
        .await?;
    assert_eq!(forbidden_post.status(), StatusCode::FORBIDDEN);

    let forbidden_get = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/team/users/{}/pairing-codes",
                    member.user_id.0
                ))
                .header("host", "zen.internal.example.com")
                .header("authorization", format!("Bearer {member_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(forbidden_get.status(), StatusCode::FORBIDDEN);

    // Admin issues pairing code -> 201 with code and qr_payload
    let created = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/team/users/{}/pairing-codes",
                    member.user_id.0
                ))
                .header("host", "zen.internal.example.com")
                .header("authorization", format!("Bearer {admin_token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"device_kind":"mobile","label":"Member Phone","ttl_secs":600}"#,
                ))?,
        )
        .await?;
    assert_eq!(created.status(), StatusCode::CREATED);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(created.into_body(), 65536).await?)?;
    let pairing_id = body["pairing_id"].as_str().unwrap().to_owned();
    let pairing_code = body["pairing_code"].as_str().unwrap().to_owned();
    assert!(pairing_code.starts_with("zen_pair_"));
    assert_eq!(body["expires_in"].as_u64(), Some(600));
    assert_eq!(
        body["qr_payload"]["origin"].as_str(),
        Some("https://zen.internal.example.com")
    );
    assert_eq!(
        body["qr_payload"]["pairing_code"].as_str(),
        Some(pairing_code.as_str())
    );

    // Admin lists pairing codes -> includes metadata, NEVER raw pairing_code
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/team/users/{}/pairing-codes",
                    member.user_id.0
                ))
                .header("host", "zen.internal.example.com")
                .header("authorization", format!("Bearer {admin_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_bytes = to_bytes(list_resp.into_body(), 65536).await?;
    let list_text = String::from_utf8_lossy(&list_bytes);
    assert!(
        !list_text.contains(&pairing_code),
        "list endpoint must never expose raw pairing code"
    );
    let list_json: serde_json::Value = serde_json::from_slice(&list_bytes)?;
    let items = list_json["items"].as_array().unwrap();
    assert!(items.iter().any(|item| item["pairing_id"] == pairing_id));

    // Non-admin member cannot revoke pairing code
    let forbidden_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/team/pairing-codes/{pairing_id}"))
                .header("host", "zen.internal.example.com")
                .header("authorization", format!("Bearer {member_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(forbidden_del.status(), StatusCode::FORBIDDEN);

    // Admin revokes pairing code -> 204
    let revoked = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/team/pairing-codes/{pairing_id}"))
                .header("host", "zen.internal.example.com")
                .header("authorization", format!("Bearer {admin_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(revoked.status(), StatusCode::NO_CONTENT);

    // Listed item now has revoked_at populated
    let after_resp = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/team/users/{}/pairing-codes",
                    member.user_id.0
                ))
                .header("host", "zen.internal.example.com")
                .header("authorization", format!("Bearer {admin_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(after_resp.status(), StatusCode::OK);
    let after_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(after_resp.into_body(), 65536).await?)?;
    let item = after_json["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["pairing_id"] == pairing_id)
        .unwrap();
    assert!(item["revoked_at"].is_i64());
    Ok(())
}

#[tokio::test]
async fn pairing_redeem_web_sets_httponly_cookie_and_authenticates_subsequent_requests(
) -> Result<()> {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("web_cookie.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let admin = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Web Admin".into(),
            org_role: OrgRole::Admin,
            enabled: true,
        })
        .await?;
    let bootstrap = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let issued = bootstrap
        .issue_pairing_code(admin.user_id, None, Some("web"), "Admin Browser", Some(600))
        .await?;

    let ingress = zen_agent_service::team_auth::TeamIngress::authentication_only_with_origin(
        None,
        Some("https://zen.internal.example.com"),
        store,
        None,
    )
    .await?;
    let app = zen_agent_service::team_auth::router(ingress);

    let redeemed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/pairing/redeem")
                .header("host", "zen.internal.example.com")
                .header("origin", "https://zen.internal.example.com")
                .header("x-zen-requested-with", "web")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"pairing_code":"{}","device_kind":"web","label":"Workstation"}}"#,
                    issued.pairing_code
                )))?,
        )
        .await?;
    assert_eq!(redeemed.status(), StatusCode::OK);
    let set_cookie = redeemed
        .headers()
        .get("set-cookie")
        .expect("web redeem must set session cookie")
        .to_str()?
        .to_owned();
    assert!(set_cookie.starts_with("zen_team_session=zen_"));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Secure"));
    assert!(set_cookie.contains("Path=/"));

    let body_bytes = to_bytes(redeemed.into_body(), 65536).await?;
    let body: serde_json::Value = serde_json::from_slice(&body_bytes)?;
    assert_eq!(body["auth_mode"].as_str(), Some("cookie"));
    assert_eq!(
        body["user_id"].as_str(),
        Some(admin.user_id.0.to_string().as_str())
    );
    assert!(
        body.get("token").is_none(),
        "web redeem must never expose raw token in JSON"
    );

    let cookie_pair = set_cookie.split(';').next().unwrap().to_owned();

    // GET /api/v1/me authenticated via HttpOnly cookie
    let me = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/me")
                .header("host", "zen.internal.example.com")
                .header("cookie", &cookie_pair)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(me.status(), StatusCode::OK);
    let me_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(me.into_body(), 65536).await?)?;
    assert_eq!(
        me_json["user_id"].as_str(),
        Some(admin.user_id.0.to_string().as_str())
    );
    assert_eq!(me_json["org_role"].as_str(), Some("admin"));

    // Cookie-authenticated POST succeeds with Origin + X-Zen-Requested-With: web
    let created = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/team/users")
                .header("host", "zen.internal.example.com")
                .header("origin", "https://zen.internal.example.com")
                .header("x-zen-requested-with", "web")
                .header("cookie", &cookie_pair)
                .header("content-type", "application/json")
                .body(Body::from(r#"{"display_name":"New Member"}"#))?,
        )
        .await?;
    assert_eq!(created.status(), StatusCode::CREATED);
    Ok(())
}

#[tokio::test]
async fn cookie_csrf_and_smuggling_defenses_block_unsafe_requests() -> Result<()> {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("csrf.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let admin = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Admin".into(),
            org_role: OrgRole::Admin,
            enabled: true,
        })
        .await?;
    let bootstrap = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let issued = bootstrap
        .issue_pairing_code(admin.user_id, None, None, "Browser", Some(600))
        .await?;

    let ingress = zen_agent_service::team_auth::TeamIngress::authentication_only_with_origin(
        None,
        Some("https://zen.internal.example.com"),
        store,
        None,
    )
    .await?;
    let app = zen_agent_service::team_auth::router(ingress);

    // Login CSRF: web redeem missing Origin -> 403
    let no_origin_redeem = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/pairing/redeem")
                .header("host", "zen.internal.example.com")
                .header("x-zen-requested-with", "web")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"pairing_code":"{}","device_kind":"web"}}"#,
                    issued.pairing_code
                )))?,
        )
        .await?;
    assert_eq!(no_origin_redeem.status(), StatusCode::FORBIDDEN);

    // Login CSRF: web redeem missing X-Zen-Requested-With -> 403
    let no_xhr_redeem = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/pairing/redeem")
                .header("host", "zen.internal.example.com")
                .header("origin", "https://zen.internal.example.com")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"pairing_code":"{}","device_kind":"web"}}"#,
                    issued.pairing_code
                )))?,
        )
        .await?;
    assert_eq!(no_xhr_redeem.status(), StatusCode::FORBIDDEN);

    // Legitimate web redeem still works (code wasn't consumed by rejected CSRF attempts)
    let redeemed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/pairing/redeem")
                .header("host", "zen.internal.example.com")
                .header("origin", "https://zen.internal.example.com")
                .header("x-zen-requested-with", "web")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"pairing_code":"{}","device_kind":"web"}}"#,
                    issued.pairing_code
                )))?,
        )
        .await?;
    assert_eq!(redeemed.status(), StatusCode::OK);
    let cookie_pair = redeemed
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    // Replay returns 400 invalid_pairing_code without echoing submitted code
    let replay = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/pairing/redeem")
                .header("host", "zen.internal.example.com")
                .header("origin", "https://zen.internal.example.com")
                .header("x-zen-requested-with", "web")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"pairing_code":"{}","device_kind":"web"}}"#,
                    issued.pairing_code
                )))?,
        )
        .await?;
    assert_eq!(replay.status(), StatusCode::BAD_REQUEST);
    let replay_text =
        String::from_utf8_lossy(&to_bytes(replay.into_body(), 65536).await?).into_owned();
    assert!(!replay_text.contains(&issued.pairing_code));
    assert!(replay_text.contains("invalid_pairing_code"));

    // Cookie POST missing Origin -> 403
    let missing_origin = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/team/users")
                .header("host", "zen.internal.example.com")
                .header("x-zen-requested-with", "web")
                .header("cookie", &cookie_pair)
                .header("content-type", "application/json")
                .body(Body::from(r#"{"display_name":"Blocked"}"#))?,
        )
        .await?;
    assert_eq!(missing_origin.status(), StatusCode::FORBIDDEN);

    // Cookie POST missing X-Zen-Requested-With -> 403
    let missing_xhr = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/team/users")
                .header("host", "zen.internal.example.com")
                .header("origin", "https://zen.internal.example.com")
                .header("cookie", &cookie_pair)
                .header("content-type", "application/json")
                .body(Body::from(r#"{"display_name":"Blocked"}"#))?,
        )
        .await?;
    assert_eq!(missing_xhr.status(), StatusCode::FORBIDDEN);

    // Duplicate session cookie smuggling -> 401
    let smuggled = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/me")
                .header("host", "zen.internal.example.com")
                .header("cookie", format!("{cookie_pair}; {cookie_pair}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(smuggled.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test]
async fn cookie_logout_revokes_token_and_clears_cookie() -> Result<()> {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("logout.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let user = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Logout User".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;
    let bootstrap = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let issued = bootstrap
        .issue_pairing_code(user.user_id, None, Some("web"), "Browser", Some(600))
        .await?;

    let ingress = zen_agent_service::team_auth::TeamIngress::authentication_only_with_origin(
        None,
        Some("https://zen.internal.example.com"),
        store,
        None,
    )
    .await?;
    let app = zen_agent_service::team_auth::router(ingress);

    let redeemed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/pairing/redeem")
                .header("host", "zen.internal.example.com")
                .header("origin", "https://zen.internal.example.com")
                .header("x-zen-requested-with", "web")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"pairing_code":"{}","device_kind":"web"}}"#,
                    issued.pairing_code
                )))?,
        )
        .await?;
    let cookie_pair = redeemed
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    let logout = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/token/revoke")
                .header("host", "zen.internal.example.com")
                .header("origin", "https://zen.internal.example.com")
                .header("x-zen-requested-with", "web")
                .header("cookie", &cookie_pair)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(logout.status(), StatusCode::NO_CONTENT);
    let cleared = logout
        .headers()
        .get("set-cookie")
        .expect("logout must clear session cookie")
        .to_str()?;
    assert!(cleared.starts_with("zen_team_session=;"));
    assert!(cleared.contains("Max-Age=0"));

    // Reusing old cookie must now be unauthorized
    let after = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/me")
                .header("host", "zen.internal.example.com")
                .header("cookie", &cookie_pair)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(after.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test]
async fn pairing_redeem_mobile_and_cli_returns_bearer_without_cookie() -> Result<()> {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("mobile_redeem.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let member = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Mobile Member".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;
    let bootstrap = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let issued = bootstrap
        .issue_pairing_code(
            member.user_id,
            None,
            Some("mobile"),
            "Member Phone",
            Some(600),
        )
        .await?;

    let ingress = zen_agent_service::team_auth::TeamIngress::authentication_only_with_origin(
        None,
        Some("https://zen.internal.example.com"),
        store,
        None,
    )
    .await?;
    let app = zen_agent_service::team_auth::router(ingress);

    // Mobile client calls without browser Origin / X-Zen-Requested-With headers
    let redeemed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/pairing/redeem")
                .header("host", "zen.internal.example.com")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"pairing_code":"{}","device_kind":"mobile","label":"iPhone 16"}}"#,
                    issued.pairing_code
                )))?,
        )
        .await?;
    assert_eq!(redeemed.status(), StatusCode::OK);
    assert!(
        redeemed.headers().get("set-cookie").is_none(),
        "mobile redeem must not emit browser cookies"
    );
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(redeemed.into_body(), 65536).await?)?;
    assert_eq!(body["auth_mode"].as_str(), Some("bearer"));
    let token = body["token"].as_str().expect("mobile bearer token");
    assert!(token.starts_with("zen_"));

    let me = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/me")
                .header("host", "zen.internal.example.com")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(me.status(), StatusCode::OK);
    Ok(())
}

#[tokio::test]
async fn team_ingress_loopback_http_origin_and_cookie_secure_flag_alignment() -> Result<()> {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("loopback.db").display()
    );
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let member = store
        .create_user(&TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "Loopback Member".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;
    let auth = Arc::new(TeamAuthService::new(store.clone(), store.clone(), None).await?);

    for valid in [
        "http://127.0.0.1:8089",
        "http://localhost:8089",
        "http://[::1]:8089",
        "https://zen.internal.example",
    ] {
        assert!(
            zen_agent_service::team_auth::TeamIngress::new(auth.clone(), valid, None).is_ok(),
            "expected valid public_origin {valid}"
        );
    }
    for invalid in [
        "http://zen.internal.example",
        "https://zen.internal.example/path",
        "https://zen.internal.example/",
    ] {
        assert!(
            zen_agent_service::team_auth::TeamIngress::new(auth.clone(), invalid, None).is_err(),
            "expected invalid public_origin {invalid}"
        );
    }

    let issued = auth
        .issue_pairing_code(
            member.user_id,
            None,
            Some("web"),
            "Local Browser",
            Some(600),
        )
        .await?;
    let ingress =
        zen_agent_service::team_auth::TeamIngress::new(auth, "http://127.0.0.1:8089", None)?;
    let app = zen_agent_service::team_auth::router(ingress);
    let redeemed = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/pairing/redeem")
                .header("host", "127.0.0.1:8089")
                .header("origin", "http://127.0.0.1:8089")
                .header("x-zen-requested-with", "web")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"pairing_code":"{}","device_kind":"web","label":"Local Browser"}}"#,
                    issued.pairing_code
                )))?,
        )
        .await?;
    assert_eq!(redeemed.status(), StatusCode::OK);
    let cookie = redeemed
        .headers()
        .get("set-cookie")
        .expect("loopback web redeem must set session cookie")
        .to_str()?;
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    assert!(
        !cookie.contains("Secure"),
        "loopback http origin must not attach Secure attribute: {cookie}"
    );
    Ok(())
}

#[tokio::test]
async fn team_service_starts_http_server_and_pairing_flow_without_feishu_config() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let workspace_root = temp.path().join("workspaces");
    std::fs::create_dir_all(&workspace_root)?;
    let sandbox_root = layout.profile_dir.join("sandbox-runtime");
    std::fs::create_dir_all(&sandbox_root)?;
    let session_metadata = sandbox_root.join("session-image.json");
    std::fs::write(&session_metadata, br#"{"schema":"v1"}"#)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&sandbox_root, std::fs::Permissions::from_mode(0o700))?;
        std::fs::set_permissions(&session_metadata, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::write(
        layout.profile_dir.join("risk-policy.toml"),
        include_str!("../../../packaging/policies/team-risk-policy.toml"),
    )?;
    let cli_path = std::env::current_exe()?;
    let http_probe = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let http_address = http_probe.local_addr()?.to_string();
    drop(http_probe);
    let public_origin = format!("http://{http_address}");

    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    config.channel_delivery_ticker_enabled = false;
    config.workspace_root = workspace_root;
    config.auth = Some(zen_agent_core::AuthProfileConfig {
        mode: zen_agent_core::AuthMode::TeamEnforced,
        channel_bridge_secret_ref: String::new(),
        listen_address: http_address.clone(),
        public_origin: Some(public_origin.clone()),
    });
    config.feishu = None;
    config.sandbox = Some(zen_agent_core::SandboxProfileConfig {
        enabled: true,
        security_schema_revision: Some("v0.20.0-m2".into()),
        fallback: zen_agent_core::SandboxFallbackProfile::Deny,
        routing: zen_agent_core::SandboxRoutingProfileConfig {
            local_interactive: zen_agent_core::SandboxRouteProfile::DockerRequired,
            acp: zen_agent_core::SandboxRouteProfile::DockerRequired,
            channel: zen_agent_core::SandboxRouteProfile::DockerRequired,
            scheduler: zen_agent_core::SandboxRouteProfile::DockerRequired,
            untrusted_extension: zen_agent_core::SandboxRouteProfile::DockerRequired,
            local_executable: zen_agent_core::SandboxRouteProfile::DockerRequired,
            mcp_stdio: zen_agent_core::SandboxRouteProfile::DockerRequired,
        },
        max_global_sessions: zen_agent_core::DEFAULT_MAX_GLOBAL_SESSIONS,
        docker: Some(zen_agent_core::DockerSandboxProfileConfig {
            enabled: true,
            image: format!("agentos/runner@sha256:{}", "a".repeat(64)),
            pull_policy: zen_agent_core::DockerPullPolicyProfile::Never,
            daemon: zen_agent_core::DockerDaemonProfile::LocalOnly,
            workspace_mount: zen_agent_core::WorkspaceMountProfile::Policy,
            read_only_rootfs: true,
            network: zen_agent_core::NetworkProfile::None,
            memory_mb: 512,
            cpu_millis: 1000,
            pids_limit: 32,
            tmpfs_mb: 64,
            writable_layer_mb: 64,
            scratch_mb: 512,
            output_mb: 64,
            timeout_seconds: 120,
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
            cap_drop_all: true,
            no_new_privileges: true,
            run_as_non_root: true,
            control: zen_agent_core::DockerControlProfileConfig {
                cli_path: cli_path.to_string_lossy().into_owned(),
                cli_trust_root: cli_path.parent().unwrap().to_string_lossy().into_owned(),
                allowed_cli_owners: std::collections::BTreeSet::from(["service-owner".into()]),
                allowed_cli_write_principals: std::collections::BTreeSet::from([
                    "service-owner".into()
                ]),
                allowed_cli_versions: std::collections::BTreeSet::from(["27.3.1".into()]),
                cli_sha256: None,
                endpoint: "unix:///var/run/docker.sock".into(),
                allowed_endpoint_owners: std::collections::BTreeSet::from(["service-owner".into()]),
                windows_pipe_servers: Vec::new(),
                control_timeout_seconds: 15,
            },
            image_identity: zen_agent_core::DockerImageIdentityProfileConfig {
                platform: "linux/amd64".into(),
                index_digest: None,
                manifest_digest: format!("sha256:{}", "a".repeat(64)),
                config_digest: format!("sha256:{}", "c".repeat(64)),
                metadata_path: session_metadata.to_string_lossy().into_owned(),
                metadata_sha256: "d".repeat(64),
            },
            container_identity: zen_agent_core::DockerContainerIdentityProfileConfig {
                uid: 65532,
                gid: 65532,
            },
            inode_limits: zen_agent_core::DockerInodeLimitProfileConfig {
                tmpfs: 4096,
                scratch: 4096,
                output: 1024,
            },
            snapshot_max_entries: 10_000,
        }),
        windows_native: None,
        linux_native: None,
        host_elevation: None,
    });
    config.approval = Some(serde_json::from_value(serde_json::json!({
        "enabled": true,
        "preset": "supervised",
        "request_ttl_seconds": 600,
        "default_decision_on_timeout": "deny",
        "allowed_scopes": ["once", "session"],
        "session_grant_ttl_seconds": 28800,
        "exact_rule_grant_ttl_seconds": 86400,
        "require_execution_audit": true,
        "background_without_operator": "deny",
        "risk_rules": {
            "read": "allow",
            "workspace_write": "approve",
            "process_execute": "approve",
            "network": "approve_once",
            "install": "approve_once",
            "destructive": "approve_once",
            "credential_access": "deny",
            "host_elevation": "approve_once"
        }
    }))?);

    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &layout.state_db_path,
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let admin = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "NoFeishu Admin".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    store.create_user(&admin).await?;
    let bootstrap = TeamAuthService::for_pairing_admin(store.clone(), store.clone());
    let issued = bootstrap
        .issue_pairing_code(admin.user_id, None, Some("web"), "Linux Browser", Some(600))
        .await?;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(zen_agent_service::run_with_listener_config_shutdown(
        listener,
        config,
        async {
            let _ = stopped.await;
        },
    ));

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let ready: serde_json::Value = {
        let mut last = None;
        for _ in 0..40 {
            match client
                .get(format!("{public_origin}/health/ready"))
                .send()
                .await
            {
                Ok(resp) if resp.status() == reqwest::StatusCode::OK => {
                    last = Some(resp.json().await?);
                    break;
                }
                _ => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
            }
        }
        last.expect("no-feishu team HTTP listener must become ready")
    };
    assert_eq!(ready["ready"], serde_json::json!(true));

    for path in ["/", "/team"] {
        let redirect = client.get(format!("{public_origin}{path}")).send().await?;
        assert_eq!(redirect.status(), reqwest::StatusCode::FOUND, "{path}");
        assert_eq!(
            redirect
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok()),
            Some("/team/")
        );
    }

    let feishu = client
        .post(format!("{public_origin}/auth/device/start"))
        .json(&serde_json::json!({"device_kind":"web","label":"browser"}))
        .send()
        .await?;
    assert_eq!(feishu.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);

    let redeemed = client
        .post(format!("{public_origin}/auth/pairing/redeem"))
        .header("origin", &public_origin)
        .header("x-zen-requested-with", "web")
        .json(&serde_json::json!({
            "pairing_code": issued.pairing_code,
            "device_kind": "web",
            "label": "Linux Browser"
        }))
        .send()
        .await?;
    assert_eq!(redeemed.status(), reqwest::StatusCode::OK);
    let cookie_pair = redeemed
        .headers()
        .get("set-cookie")
        .expect("session cookie")
        .to_str()?
        .split(';')
        .next()
        .expect("cookie kv")
        .to_owned();

    let me = client
        .get(format!("{public_origin}/api/v1/me"))
        .header("cookie", &cookie_pair)
        .send()
        .await?;
    assert_eq!(me.status(), reqwest::StatusCode::OK);
    let me_json: serde_json::Value = me.json().await?;
    assert_eq!(me_json["display_name"], serde_json::json!("NoFeishu Admin"));

    let workspaces = client
        .get(format!("{public_origin}/api/v1/workspaces"))
        .header("cookie", &cookie_pair)
        .send()
        .await?;
    assert_eq!(workspaces.status(), reqwest::StatusCode::OK);

    let revoked = client
        .post(format!("{public_origin}/auth/token/revoke"))
        .header("cookie", &cookie_pair)
        .header("origin", &public_origin)
        .header("x-zen-requested-with", "web")
        .send()
        .await?;
    assert_eq!(revoked.status(), reqwest::StatusCode::NO_CONTENT);

    let after = client
        .get(format!("{public_origin}/api/v1/me"))
        .header("cookie", &cookie_pair)
        .send()
        .await?;
    assert_eq!(after.status(), reqwest::StatusCode::UNAUTHORIZED);

    let _ = stop.send(());
    task.await??;
    Ok(())
}
