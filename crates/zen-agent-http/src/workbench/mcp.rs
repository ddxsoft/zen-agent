use std::collections::{HashMap, HashSet};

use axum::{
    extract::{rejection::QueryRejection, Query, State},
    Json,
};
use serde_json::{json, Value};

use super::{error::WorkbenchApiError, WorkbenchState};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";

fn parse_query(
    params: Vec<(String, String)>,
    allowed: &[&str],
) -> Result<HashMap<String, String>, WorkbenchApiError> {
    let mut seen = HashSet::new();
    let mut values = HashMap::new();
    for (key, value) in params {
        if !allowed.contains(&key.as_str())
            || !seen.insert(key.clone())
            || value.chars().any(char::is_control)
        {
            return Err(WorkbenchApiError::invalid_input());
        }
        values.insert(key, value);
    }
    Ok(values)
}

fn map_mcp_error(error: impl std::fmt::Display) -> WorkbenchApiError {
    let message = error.to_string();
    let code = message.split(':').next().unwrap_or(&message).trim();
    if code.contains("unknown MCP server") || code.ends_with(".not_found") {
        WorkbenchApiError::not_found()
    } else if code.contains("invalid") || code.contains("must be 1-64 ASCII") {
        WorkbenchApiError::invalid_input()
    } else {
        tracing::warn!(reason = %message, "workbench MCP read request failed");
        WorkbenchApiError::unavailable()
    }
}

fn redacted_text(value: &str, max_chars: usize) -> String {
    zen_agent_domain::redact_metadata_text(value)
        .chars()
        .filter(|ch| !ch.is_control())
        .take(max_chars)
        .collect()
}

fn server_json(server: &zen_agent_domain::McpServerOperatorSnapshot) -> Value {
    let conflicts = server
        .descriptor_hint_conflicts
        .iter()
        .map(|name| redacted_text(name, 128))
        .collect::<Vec<_>>();
    json!({
        "server_id": server.server_id,
        "display_name": redacted_text(&server.display_name, 200),
        "enabled": server.enabled,
        "transport": server.transport,
        "read_only": server.read_only,
        "runtime_state": server.runtime_state,
        "reason_code": server.reason_code,
        "grant_status": server.grant_status,
        "active_mutation_grant_count": server.active_mutation_grant_count,
        "mutation_scope": server
            .mutation_scope
            .as_deref()
            .map(|scope| redacted_text(scope, 256)),
        "descriptor_hint_conflicts": conflicts,
        "next_action": server.next_action.as_deref().map(|action| redacted_text(action, 128)),
    })
}

pub(crate) async fn list_servers(
    State(state): State<WorkbenchState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    parse_query(params, &[])?;
    let servers = state
        .app
        .extensions()
        .list_mcp_servers_for_operator()
        .await
        .map_err(map_mcp_error)?;
    let items = servers.iter().map(server_json).collect::<Vec<_>>();
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "items": items,
    })))
}

pub(crate) async fn list_grants(
    State(state): State<WorkbenchState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query(params, &["server_id"])?;
    let raw_server_id = query
        .get("server_id")
        .ok_or_else(WorkbenchApiError::invalid_input)?;
    let server_id = zen_agent_domain::McpServerId::new(raw_server_id.clone())
        .map_err(|_| WorkbenchApiError::invalid_input())?;
    let server = state
        .app
        .extensions()
        .inspect_mcp_server_for_operator(server_id.as_str().to_owned())
        .await
        .map_err(map_mcp_error)?;
    let grants = state
        .app
        .list_mcp_tool_grants_for_server(server_id.as_str())
        .await
        .map_err(map_mcp_error)?;
    let now = time::OffsetDateTime::now_utc();
    let server_grant_ready = server.grant_status.as_deref() == Some("ready");
    let items = grants
        .into_iter()
        .map(|grant| {
            let is_active = server_grant_ready
                && server.mutation_scope.as_deref().is_some_and(|scope| {
                    grant.is_active_for(now, &server.config_digest, scope)
                });
            json!({
                "normalized_tool_name": redacted_text(grant.normalized_tool_name(), 256),
                "risk_class": grant.risk_class().as_str(),
                "workspace_scope": grant.workspace_scope().map(|scope| redacted_text(scope, 256)),
                "network_scope": grant.network_scope().map(|scope| redacted_text(scope, 256)),
                "approval_mode": grant.approval_mode().map(|mode| redacted_text(mode, 128)),
                "policy_revision": grant.policy_revision().map(|revision| redacted_text(revision, 128)),
                "expires_at": grant.expires_at().map(|value| redacted_text(value, 128)),
                "config_digest": grant.config_digest().map(|digest| redacted_text(digest, 128)),
                "is_active": is_active,
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "server_id": server_id.as_str(),
        "items": items,
    })))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::{to_bytes, Body};
    use axum::http::{header, HeaderMap, Method, Request, StatusCode};
    use axum::Router;
    use serde_json::{json, Value};
    use time::format_description::well_known::Rfc3339;
    use time::OffsetDateTime;
    use zen_agent_adapters::SqliteRuntimeStateStore;
    use zen_agent_app::{
        digest_mcp_config, stdio_mcp_trust_policy_for_test, McpOperatorConfigCatalogInput,
        McpOperatorConfigInput, RuntimeBuilder,
    };
    use zen_agent_domain::{
        BackendGeneration, BackendHealth, BackendKind, CapabilitySet, McpServerId,
        McpToolGrant, McpToolRiskClass, SandboxAttestation,
    };
    use zen_agent_ports::{ExternalSourceTrustPolicyStorePort, McpToolGrantStorePort};

    use super::super::test_support::{authorized_request, call, router_for_app};

    struct Fixture {
        router: Router,
        app: zen_agent_app::ZenAgentApp,
        _dir: tempfile::TempDir,
        workspace: std::path::PathBuf,
    }

    fn backend_health(kind: BackendKind) -> BackendHealth {
        BackendHealth::Ready(
            SandboxAttestation::new(
                kind,
                "test-backend-v1".to_owned(),
                CapabilitySet::new(std::iter::empty()),
                None,
                BackendGeneration::new(1).unwrap(),
                Vec::new(),
            )
            .unwrap(),
        )
    }

    fn write_config() -> McpOperatorConfigInput {
        McpOperatorConfigInput {
            server_id: "writer".to_owned(),
            display_name: "Writer_ghp_displaysecret0123456789".to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            command: Some("bundle/server".to_owned()),
            args: vec!["--stdio".to_owned()],
            env_keys: vec!["MCP_WRITER_TOKEN".to_owned()],
            credential_ref: Some("credential.mcp.writer.secret".to_owned()),
            allowed_tool_name_prefixes: vec!["mcp.writer.".to_owned()],
            allowed_tool_names: vec!["write_doc".to_owned()],
            allowed_mutation_tools: vec!["write_doc".to_owned()],
            mutation_risk_class: Some("write_workspace".to_owned()),
            mutation_scope: Some("docs/out".to_owned()),
            mutation_grant_ttl_secs: 86_400,
            mutation_max_input_bytes: 65_536,
            mutation_max_output_bytes: 131_072,
            read_only: false,
            trust_state: Some("trusted".to_owned()),
            startup_policy: "manual".to_owned(),
            timeout_secs: 10,
            connect_timeout_secs: 10,
            request_timeout_secs: 10,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 65_536,
            ..Default::default()
        }
    }

    async fn fixture_with_health(health: Option<BackendHealth>) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(workspace.join("docs/out")).unwrap();
        let database = dir.path().join("runtime.sqlite3");
        let database_url = format!(
            "sqlite://{}",
            database.to_string_lossy().replace('\\', "/")
        );
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(
            &database,
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap(),
        )
        .await
        .unwrap();
        store
            .upsert_trust_policy(
                stdio_mcp_trust_policy_for_test(
                    "00000000-0000-0000-0000-000000000730",
                    "mcp.writer",
                )
                .unwrap(),
            )
            .await
            .unwrap();
        let config = write_config();
        let config_digest = digest_mcp_config(&config);
        let expires_at = (OffsetDateTime::now_utc() + time::Duration::hours(1))
            .format(&Rfc3339)
            .unwrap();
        let grant = McpToolGrant::mutation(
            McpServerId::new("writer").unwrap(),
            "mcp.writer.write_doc".to_owned(),
            McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            "docs/out",
            "none",
            65_536,
            131_072,
            "once_or_session",
            Some(expires_at),
            "v0.32.0-mcp-stdio-write",
        )
        .unwrap()
        .with_config_digest(config_digest)
        .unwrap();
        store.upsert_mcp_tool_grant(grant).await.unwrap();
        let mut builder = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url)
            .with_sqlite_runtime_state_store(store.clone())
            .with_workspace_root(workspace.clone())
            .with_external_source_trust_policy_store(Arc::new(store.clone()))
            .with_mcp_operator_store(Arc::new(store))
            .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
                configs: vec![config],
                errors: Vec::new(),
            });
        if let Some(health) = health {
            builder = builder
                .with_sandbox_runtime_health_for_test(health)
                .await
                .unwrap();
        }
        let app = builder.build().await.unwrap();
        let router = router_for_app(app.clone());
        Fixture {
            router,
            app,
            _dir: dir,
            workspace,
        }
    }

    async fn send(router: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
        let response = tower::ServiceExt::oneshot(router.clone(), request)
            .await
            .expect("router response");
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .expect("response body");
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                Value::String(String::from_utf8_lossy(&bytes).into_owned())
            })
        };
        (status, headers, value)
    }

    #[tokio::test]
    async fn capabilities_reports_mcp_write_only_for_personal_docker_ready() {
        let (ready, app, _state) = super::super::test_support::fixture().await;
        let native_health = backend_health(BackendKind::WindowsNative);
        assert!(!app.supports_mcp_write().await, "no bridge is not ready");
        let (status, _, body) = call(
            &ready,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["features"]["mcp_write"], false, "{body}");

        let docker = fixture_with_health(Some(backend_health(BackendKind::Docker))).await;
        assert!(docker.app.supports_mcp_write().await);
        let (status, _, body) = call(
            &docker.router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["features"]["mcp_write"], true, "{body}");

        let native = fixture_with_health(Some(native_health)).await;
        assert!(!native.app.supports_mcp_write().await);
        let (status, _, body) = call(
            &native.router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["features"]["mcp_write"], false, "{body}");

        let dir = tempfile::tempdir().unwrap();
        let team_policy = dir.path().join("team-risk-policy.toml");
        std::fs::write(
            &team_policy,
            "schema_revision = 1\n\n[risk]\nread_workspace = \"allow\"\nwrite_workspace = \"allow\"\nexecute_process = \"approve_session\"\nexternal_mutation = \"approve_once\"\nsensitive_shared = \"approve_maintainer\"\n",
        )
        .unwrap();
        let team_workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&team_workspace).unwrap();
        let team = RuntimeBuilder::sqlite_defaults()
            .with_database_url(format!(
                "sqlite://{}",
                dir.path()
                    .join("team.sqlite3")
                    .to_string_lossy()
                    .replace('\\', "/")
            ))
            .with_workspace_root(team_workspace)
            .with_team_enforced(true)
            .with_team_risk_policy_path(team_policy)
            .with_sandbox_runtime_health_for_test(backend_health(BackendKind::Docker))
            .await
            .unwrap()
            .build()
            .await
            .unwrap();
        assert!(
            !team.supports_mcp_write().await,
            "team edition is always read-only"
        );
        let team_router = router_for_app(team);
        let (status, _, body) = call(
            &team_router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["features"]["mcp_write"], false, "{body}");
    }

    #[tokio::test]
    async fn mcp_servers_enforces_auth_origin_query_method_and_redacts_output() {
        let fixture = fixture_with_health(Some(backend_health(BackendKind::Docker))).await;
        let router = &fixture.router;

        let mut unauthenticated =
            authorized_request(Method::GET, "/api/workbench/v1/mcp/servers", None);
        unauthenticated.headers_mut().remove(header::AUTHORIZATION);
        let (status, _, body) = send(router, unauthenticated).await;
        assert_eq!(status, 401, "{body}");
        assert_eq!(body["error"], "workbench.unauthenticated");

        let mut bad_origin = authorized_request(Method::GET, "/api/workbench/v1/mcp/servers", None);
        bad_origin
            .headers_mut()
            .insert(header::ORIGIN, "http://evil.example".parse().unwrap());
        let (status, _, body) = send(router, bad_origin).await;
        assert_eq!(status, 403, "{body}");
        assert_eq!(body["error"], "workbench.origin_denied");

        let (status, _, body) = call(
            router,
            Method::GET,
            "/api/workbench/v1/mcp/servers?unexpected=1",
            None,
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], "workbench.invalid_input");

        let (status, _, body) = call(
            router,
            Method::POST,
            "/api/workbench/v1/mcp/servers",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 405, "{body}");
        assert_eq!(body["error"], "workbench.method_not_allowed");

        let (status, _, body) = call(
            router,
            Method::GET,
            "/api/workbench/v1/mcp/servers",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        let items = body["items"].as_array().expect("servers");
        assert_eq!(items.len(), 1, "{body}");
        let server = &items[0];
        assert_eq!(server["server_id"], "writer");
        assert_eq!(server["enabled"], true);
        assert_eq!(server["transport"], "stdio");
        assert_eq!(server["read_only"], false);
        assert_eq!(server["grant_status"], "ready");
        assert_eq!(server["active_mutation_grant_count"], 1);
        assert_eq!(server["mutation_scope"], "docs/out");
        assert_eq!(server["descriptor_hint_conflicts"], json!([]));
        assert!(server["runtime_state"].is_string());
        assert!(server["reason_code"].is_string());
        assert!(server["next_action"].is_string());
        let rendered = body.to_string();
        assert!(!rendered.contains("ghp_displaysecret"), "{rendered}");
        assert!(!rendered.contains("MCP_WRITER_TOKEN"), "{rendered}");
        assert!(!rendered.contains("credential.mcp.writer.secret"), "{rendered}");
        assert!(
            !rendered.contains(&fixture.workspace.to_string_lossy().replace('\\', "/")),
            "raw workspace path leaked: {rendered}"
        );
    }

    #[tokio::test]
    async fn mcp_grants_requires_valid_known_server_and_reports_active_grant() {
        let fixture = fixture_with_health(None).await;
        let router = &fixture.router;

        for path in [
            "/api/workbench/v1/mcp/grants",
            "/api/workbench/v1/mcp/grants?server_id=",
            "/api/workbench/v1/mcp/grants?server_id=bad/id",
            "/api/workbench/v1/mcp/grants?server_id=writer&extra=1",
        ] {
            let (status, _, body) = call(router, Method::GET, path, None).await;
            assert_eq!(status, 400, "{path}: {body}");
            assert_eq!(body["error"], "workbench.invalid_input");
        }

        let (status, _, body) = call(
            router,
            Method::GET,
            "/api/workbench/v1/mcp/grants?server_id=missing",
            None,
        )
        .await;
        assert_eq!(status, 404, "{body}");
        assert_eq!(body["error"], "workbench.not_found");

        let (status, _, body) = call(
            router,
            Method::POST,
            "/api/workbench/v1/mcp/grants?server_id=writer",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 405, "{body}");
        assert_eq!(body["error"], "workbench.method_not_allowed");

        let (status, _, body) = call(
            router,
            Method::GET,
            "/api/workbench/v1/mcp/grants?server_id=writer",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["server_id"], "writer");
        let items = body["items"].as_array().expect("grants");
        assert_eq!(items.len(), 1, "{body}");
        let grant = &items[0];
        assert_eq!(grant["normalized_tool_name"], "mcp.writer.write_doc");
        assert_eq!(grant["risk_class"], "write_workspace");
        assert_eq!(grant["workspace_scope"], "docs/out");
        assert_eq!(grant["network_scope"], "none");
        assert_eq!(grant["approval_mode"], "once_or_session");
        assert_eq!(grant["policy_revision"], "v0.32.0-mcp-stdio-write");
        assert!(grant["expires_at"].as_str().is_some());
        assert!(grant["config_digest"]
            .as_str()
            .is_some_and(|digest| digest.starts_with("sha256:")));
        assert_eq!(grant["is_active"], true);
        let rendered = body.to_string();
        assert!(!rendered.contains("MCP_WRITER_TOKEN"), "{rendered}");
        assert!(!rendered.contains("credential.mcp.writer.secret"), "{rendered}");
        assert!(
            !rendered.contains(&fixture.workspace.to_string_lossy().replace('\\', "/")),
            "raw workspace path leaked: {rendered}"
        );
    }
}
