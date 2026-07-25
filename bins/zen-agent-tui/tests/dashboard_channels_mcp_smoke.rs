use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{sleep, Duration};
use uuid::Uuid;
use zen_agent_tui::dashboard::DashboardTabPanel;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|err| panic!("failed to read {path}: {err}"))
}

fn identity(
    id: &str,
    adapter_id: &str,
    external_user_id: &str,
    workspace_id: &str,
) -> zen_agent_tui::client::ChannelIdentityBindingSnapshot {
    zen_agent_tui::client::ChannelIdentityBindingSnapshot {
        identity_binding_id: id.to_owned(),
        adapter_id: adapter_id.to_owned(),
        external_user_id: external_user_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        state: "REVIEW_NEEDED".to_owned(),
    }
}

fn thread(
    id: &str,
    adapter_id: &str,
    external_thread_id: &str,
    session_id: &str,
) -> zen_agent_tui::client::ChannelThreadBindingSnapshot {
    zen_agent_tui::client::ChannelThreadBindingSnapshot {
        thread_binding_id: id.to_owned(),
        adapter_id: adapter_id.to_owned(),
        external_thread_id: external_thread_id.to_owned(),
        session_id: session_id.to_owned(),
        state: "REVIEW_NEEDED".to_owned(),
    }
}

fn diagnostic(
    adapter_id: &str,
    external_user_id: &str,
    external_thread_id: &str,
    binding_decision_id: &str,
) -> zen_agent_tui::client::ChannelIngressDiagnosticSnapshot {
    zen_agent_tui::client::ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: format!("diag-{external_user_id}-{external_thread_id}"),
        adapter_id: adapter_id.to_owned(),
        external_message_id: "msg-1".to_owned(),
        external_thread_id: external_thread_id.to_owned(),
        external_user_id: external_user_id.to_owned(),
        binding_state: "REVIEW_NEEDED".to_owned(),
        duplicate_reason: String::new(),
        out_of_order_reason: String::new(),
        attachment_skipped_reason: String::new(),
        payload_hash: "sha256:abc".to_owned(),
        cursor: "cursor-1".to_owned(),
        received_at: "2026-07-09T00:00:00Z".to_owned(),
        normalized_at: "2026-07-09T00:00:00Z".to_owned(),
        binding_decision_id: binding_decision_id.to_owned(),
    }
}

fn decision(
    adapter_id: &str,
    external_user_id: &str,
    external_thread_id: &str,
) -> zen_agent_tui::client::ChannelBindingDecisionSnapshot {
    zen_agent_tui::client::ChannelBindingDecisionSnapshot {
        binding_decision_id: "decision-1".to_owned(),
        adapter_id: adapter_id.to_owned(),
        external_user_id: external_user_id.to_owned(),
        external_thread_id: external_thread_id.to_owned(),
        decision_kind: "PENDING".to_owned(),
        reason: "review".to_owned(),
        operator_id: "operator".to_owned(),
        created_at: "2026-07-09T00:00:00Z".to_owned(),
    }
}

fn channel_review_snapshot() -> zen_agent_tui::dashboard::channels_tab::ChannelReviewSnapshot {
    zen_agent_tui::dashboard::channels_tab::ChannelReviewSnapshot {
        bindings: zen_agent_tui::client::ChannelBindingsSnapshot {
            identity_bindings: vec![identity(
                "identity-1",
                "feishu.default",
                "ou_user_1",
                "workspace-1",
            )],
            thread_bindings: vec![thread(
                "thread-binding-1",
                "feishu.default",
                "thread-1",
                "session-1",
            )],
        },
        decisions: vec![decision("feishu.default", "ou_user_1", "thread-1")],
        diagnostics: vec![diagnostic(
            "feishu.default",
            "ou_user_1",
            "thread-1",
            "decision-1",
        )],
        pairings: vec![],
        traces: vec![],
    }
}

fn multi_user_channel_review_snapshot(
) -> zen_agent_tui::dashboard::channels_tab::ChannelReviewSnapshot {
    zen_agent_tui::dashboard::channels_tab::ChannelReviewSnapshot {
        bindings: zen_agent_tui::client::ChannelBindingsSnapshot {
            identity_bindings: vec![
                identity("identity-alice", "feishu.default", "alice", "workspace-1"),
                identity("identity-bob", "feishu.default", "bob", "workspace-1"),
            ],
            thread_bindings: vec![
                thread(
                    "thread-binding-alice",
                    "feishu.default",
                    "thread-alice",
                    "session-alice",
                ),
                thread(
                    "thread-binding-bob",
                    "feishu.default",
                    "thread-bob",
                    "session-bob",
                ),
            ],
        },
        decisions: vec![],
        diagnostics: vec![
            diagnostic("feishu.default", "alice", "thread-alice", ""),
            diagnostic("feishu.default", "bob", "thread-bob", ""),
        ],
        pairings: vec![],
        traces: vec![],
    }
}

#[test]
fn channel_rows_use_snapshot_workspace_for_review_intents() {
    let snapshot = channel_review_snapshot();
    let rows = zen_agent_tui::dashboard::channels_tab::compose_channel_review_rows(
        &snapshot.bindings,
        &snapshot.decisions,
        &snapshot.diagnostics,
    );

    let row = rows
        .iter()
        .find(|row| row.external_user_id.as_deref() == Some("ou_user_1"))
        .unwrap();
    assert_eq!(row.workspace_id.as_deref(), Some("workspace-1"));
    assert_eq!(row.external_thread_id.as_deref(), Some("thread-1"));
    assert_eq!(row.session_id.as_deref(), Some("session-1"));
    assert!(row.can_review());
}

#[test]
fn channels_tab_approve_key_opens_confirm_then_queues_snapshot_intent() {
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(channel_review_snapshot());
    assert_eq!(
        tab.handle_key(key(KeyCode::Char('a'), KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("confirm approve channel binding".to_owned())
    );
    assert_eq!(
        tab.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("queued channel approve".to_owned())
    );

    let intent = tab.take_pending_intent().unwrap();
    assert_eq!(intent.adapter_id(), "feishu.default");
    assert_eq!(intent.external_user_id(), Some("ou_user_1"));
    assert_eq!(intent.external_thread_id(), Some("thread-1"));
    assert_eq!(intent.workspace_id(), Some("workspace-1"));
}

#[test]
fn channels_tab_reject_key_queues_snapshot_intent_after_confirm() {
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(channel_review_snapshot());
    let _ = tab.handle_key(key(KeyCode::Char('r'), KeyModifiers::NONE));
    assert_eq!(
        tab.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("queued channel reject".to_owned())
    );

    let intent = tab.take_pending_intent().unwrap();
    assert_eq!(intent.external_user_id(), Some("ou_user_1"));
    assert_eq!(intent.external_thread_id(), Some("thread-1"));
    assert_eq!(intent.workspace_id(), Some("workspace-1"));
}

#[test]
fn channels_tab_reset_key_requires_confirm_then_queues_snapshot_intent() {
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(channel_review_snapshot());

    assert_eq!(
        tab.handle_key(key(KeyCode::Char('R'), KeyModifiers::SHIFT)),
        zen_agent_tui::dashboard::TabAction::Status("confirm reset channel binding".to_owned())
    );
    assert!(tab.take_pending_intent().is_none());
    assert_eq!(
        tab.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("queued channel reset".to_owned())
    );

    assert!(matches!(
        tab.take_pending_intent(),
        Some(zen_agent_tui::dashboard::channels_tab::ChannelIntent::Reset {
            binding_kind,
            binding_id,
            ..
        }) if binding_kind == "identity" && binding_id == "identity-1"
    ));
}

#[test]
fn channels_tab_reset_disabled_when_binding_id_is_absent() {
    let mut snapshot = channel_review_snapshot();
    snapshot.bindings.identity_bindings[0]
        .identity_binding_id
        .clear();
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(snapshot);

    assert_eq!(
        tab.handle_key(key(KeyCode::Char('R'), KeyModifiers::SHIFT)),
        zen_agent_tui::dashboard::TabAction::Status(
            "channel reset unavailable for selected row".to_owned()
        )
    );
    assert!(tab.take_pending_intent().is_none());
}

#[test]
fn channels_tab_filter_mode_limits_rendered_rows() {
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(multi_user_channel_review_snapshot());

    let _ = tab.handle_key(key(KeyCode::Char('/'), KeyModifiers::NONE));
    let _ = tab.handle_key(key(KeyCode::Char('b'), KeyModifiers::NONE));
    let rendered = tab
        .draw_lines(&zen_agent_tui::dashboard::DashboardState::new(
            "http://127.0.0.1:50051".to_owned(),
            zen_agent_tui::dashboard::DashboardTab::Channels,
            None,
        ))
        .join("\n");

    assert!(rendered.contains("bob"));
    assert!(!rendered.contains("alice"));
}

#[test]
fn channels_tab_enter_opens_detail_for_selected_row() {
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(channel_review_snapshot());

    assert_eq!(
        tab.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("opened channel detail".to_owned())
    );
    let rendered = tab
        .draw_lines(&zen_agent_tui::dashboard::DashboardState::new(
            "http://127.0.0.1:50051".to_owned(),
            zen_agent_tui::dashboard::DashboardTab::Channels,
            None,
        ))
        .join("\n");
    assert!(rendered.contains("Channel Detail"));
    assert!(rendered.contains("workspace_id: workspace-1"));
}

#[test]
fn channels_tab_redacts_rendered_sensitive_values() {
    let mut snapshot = channel_review_snapshot();
    snapshot.bindings.identity_bindings[0].external_user_id =
        "Bearer secret-token password=plain".to_owned();
    snapshot.diagnostics[0].external_user_id = "Bearer secret-token password=plain".to_owned();
    let mut tab = zen_agent_tui::dashboard::channels_tab::ChannelsTab::new();
    tab.set_snapshot(snapshot);

    let rendered = tab
        .draw_lines(&zen_agent_tui::dashboard::DashboardState::new(
            "http://127.0.0.1:50051".to_owned(),
            zen_agent_tui::dashboard::DashboardTab::Channels,
            None,
        ))
        .join("\n");

    assert!(rendered.contains("REDACTED"));
    assert!(!rendered.contains("secret-token"));
    assert!(!rendered.contains("password=plain"));
}

#[test]
fn channel_review_intent_disabled_without_diagnostic_user_thread_pair() {
    let mut snapshot = channel_review_snapshot();
    snapshot.diagnostics.clear();
    let rows = zen_agent_tui::dashboard::channels_tab::compose_channel_review_rows(
        &snapshot.bindings,
        &snapshot.decisions,
        &snapshot.diagnostics,
    );

    let row = rows
        .iter()
        .find(|row| row.external_user_id.as_deref() == Some("ou_user_1"))
        .unwrap();
    assert_eq!(row.external_thread_id.as_deref(), None);
    assert!(!row.can_review());
}

#[test]
fn channel_review_rows_do_not_cross_pair_multiple_users_and_threads() {
    let snapshot = multi_user_channel_review_snapshot();
    let rows = zen_agent_tui::dashboard::channels_tab::compose_channel_review_rows(
        &snapshot.bindings,
        &snapshot.decisions,
        &snapshot.diagnostics,
    );

    let alice = rows
        .iter()
        .find(|row| row.external_user_id.as_deref() == Some("alice"))
        .unwrap();
    let bob = rows
        .iter()
        .find(|row| row.external_user_id.as_deref() == Some("bob"))
        .unwrap();
    assert_eq!(alice.external_thread_id.as_deref(), Some("thread-alice"));
    assert_eq!(bob.external_thread_id.as_deref(), Some("thread-bob"));
    assert_ne!(alice.external_thread_id, bob.external_thread_id);
}

#[tokio::test]
async fn channel_approve_submits_operator_intent() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    seed_channel_ingress(
        endpoint.clone(),
        "email.default",
        "msg-approve",
        "thread-approve",
        "sender@example.com",
    )
    .await?;

    let rendered = zen_agent_tui::run_dashboard_channels_script_for_test(
        endpoint.clone(),
        vec![zen_agent_tui::ChannelDashboardTestAction::ApproveSelected],
        160,
        32,
    )
    .await?;

    assert!(rendered.contains("Channel intent applied"));
    assert!(rendered.contains("ACTIVE") || rendered.contains("APPROVED"));
    let decisions =
        zen_agent_tui::client::fetch_channel_binding_decisions(endpoint.clone(), None, 10).await?;
    assert!(decisions.iter().any(|decision| {
        decision.external_user_id == "sender@example.com"
            && decision.external_thread_id == "thread-approve"
            && decision.operator_id == "tui-dashboard"
            && decision.reason == "approved from tui dashboard"
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channel_reject_submits_operator_intent() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    seed_channel_ingress(
        endpoint.clone(),
        "email.default",
        "msg-reject",
        "thread-reject",
        "reject@example.com",
    )
    .await?;

    let rendered = zen_agent_tui::run_dashboard_channels_script_for_test(
        endpoint.clone(),
        vec![zen_agent_tui::ChannelDashboardTestAction::RejectSelected],
        160,
        32,
    )
    .await?;

    assert!(rendered.contains("Channel intent applied"));
    let decisions =
        zen_agent_tui::client::fetch_channel_binding_decisions(endpoint.clone(), None, 10).await?;
    assert!(decisions.iter().any(|decision| {
        decision.external_user_id == "reject@example.com"
            && decision.external_thread_id == "thread-reject"
            && decision.operator_id == "tui-dashboard"
            && decision.reason == "rejected from tui dashboard"
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channel_reset_uses_binding_id_from_selected_row() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    seed_channel_ingress(
        endpoint.clone(),
        "email.default",
        "msg-reset",
        "thread-reset",
        "reset@example.com",
    )
    .await?;

    let rendered = zen_agent_tui::run_dashboard_channels_script_for_test(
        endpoint.clone(),
        vec![zen_agent_tui::ChannelDashboardTestAction::ResetSelected],
        160,
        32,
    )
    .await?;

    assert!(rendered.contains("Channel intent applied"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("Bearer "));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channel_approve_refreshes_list_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    seed_channel_ingress(
        endpoint.clone(),
        "email.default",
        "msg-refresh",
        "thread-refresh",
        "refresh@example.com",
    )
    .await?;

    let rendered = zen_agent_tui::run_dashboard_channels_script_for_test(
        endpoint.clone(),
        vec![zen_agent_tui::ChannelDashboardTestAction::ApproveSelected],
        160,
        32,
    )
    .await?;

    assert!(rendered.contains("refresh@example.com"));
    assert!(rendered.contains("APPROVED") || rendered.contains("ACTIVE"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channel_intent_error_is_redacted() -> Result<()> {
    let mut state = zen_agent_tui::dashboard::DashboardState::new(
        "http://127.0.0.1:1?tenant_access_token=hidden".to_owned(),
        zen_agent_tui::dashboard::DashboardTab::Channels,
        None,
    );
    let mut panels = zen_agent_tui::dashboard::DashboardPanels::operator_m4(None);
    panels.set_channel_intent_for_test(
        zen_agent_tui::dashboard::channels_tab::ChannelIntent::Refresh,
    )?;

    let result = zen_agent_tui::dashboard::dispatch_pending_channel_intent_for_test(
        state.endpoint.clone(),
        &mut state,
        &mut panels,
    )
    .await;

    assert!(result.is_err());
    let message = result.unwrap_err().to_string();
    assert!(message.contains("REDACTED"));
    assert!(!message.contains("tenant_access_token"));
    Ok(())
}

async fn seed_channel_ingress(
    endpoint: String,
    adapter_id: &str,
    external_message_id: &str,
    external_thread_id: &str,
    external_user_id: &str,
) -> Result<()> {
    use zen_agent_proto::control::{
        channel_control_client::ChannelControlClient, SetChannelEnabledRequest,
        SubmitChannelIngressRequest,
    };

    let mut channels = ChannelControlClient::connect(endpoint).await?;
    channels
        .set_channel_enabled(SetChannelEnabledRequest {
            adapter_id: adapter_id.to_owned(),
            enabled: true,
        })
        .await?;
    channels
        .submit_channel_ingress(SubmitChannelIngressRequest {
            adapter_id: adapter_id.to_owned(),
            external_message_id: external_message_id.to_owned(),
            external_thread_id: external_thread_id.to_owned(),
            external_user_id: external_user_id.to_owned(),
            text: "review me".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?;
    Ok(())
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let database_url = temp_sqlite_database_url("dashboard-channels-mcp-smoke");
    let workspace_root = temp_workspace_root("dashboard-channels-mcp-workspace")?;

    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown_database_url_workspace_root(
            listener,
            database_url,
            workspace_root,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });

    wait_for_serving(&endpoint).await?;
    Ok((endpoint, shutdown_tx, server_task))
}

async fn wait_for_serving(endpoint: &str) -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    for _ in 0..40 {
        if let Ok(mut client) = HealthControlClient::connect(endpoint.to_owned()).await {
            if let Ok(reply) = client.check(HealthCheckRequest {}).await {
                if reply.into_inner().status == "SERVING" {
                    return Ok(());
                }
            }
        }
        sleep(Duration::from_millis(50)).await;
    }

    anyhow::bail!("service never reached SERVING")
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn temp_workspace_root(name: &str) -> Result<PathBuf> {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn mcp_server(
    server_id: &str,
    enabled: bool,
    authorization_state: Option<&str>,
) -> zen_agent_tui::client::McpServerOperatorSnapshot {
    zen_agent_tui::client::McpServerOperatorSnapshot {
        server_id: server_id.to_owned(),
        display_name: format!("Server {server_id}"),
        enabled,
        transport: "stdio".to_owned(),
        endpoint_summary: String::new(),
        network_egress_posture: "not_required".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.ready".to_owned(),
        config_digest: format!("sha256:{server_id}"),
        startup_policy: "manual".to_owned(),
        read_only: true,
        operator_attest_read_only: false,
        read_only_source: "none".to_owned(),
        credential_refs: vec!["tenant_access_token=hidden".to_owned()],
        trust_state: "trusted".to_owned(),
        allowed_tool_name_prefixes: vec![format!("mcp.{server_id}.")],
        allowed_resource_uri_prefixes: vec![format!("mcp://{server_id}/")],
        latest_check: None,
        next_action: "none".to_owned(),
        runtime_kind: "process".to_owned(),
        runtime_source: "system".to_owned(),
        runtime_resolution_state: "resolved".to_owned(),
        runtime_version: "1.0.0".to_owned(),
        runtime_path_label: "fake-docs".to_owned(),
        runtime_reason_code: String::new(),
        authorization_state: authorization_state.map(str::to_owned),
        authorization_reason_code: authorization_state.map(|_| "mcp.oauth.pkce.pending".to_owned()),
        authorization_expiry: None,
        authorization_redaction_marker: Some("AUTH_MARKER".to_owned()),
    }
}

fn mcp_authorization(server_id: &str) -> zen_agent_tui::client::McpAuthorizationSnapshot {
    zen_agent_tui::client::McpAuthorizationSnapshot {
        server_id: server_id.to_owned(),
        state: "PENDING".to_owned(),
        reason_code: "mcp.oauth.pkce.pending".to_owned(),
        job_id: "job-1".to_owned(),
        job_state: "PENDING".to_owned(),
        next_action: "Open authorization URL".to_owned(),
        redaction_marker: "REDACTED_AUTH".to_owned(),
        grant_type: "authorization_code_pkce".to_owned(),
        binding_digest: "digest:redacted".to_owned(),
    }
}

#[test]
fn mcp_tab_shows_redacted_auth_state() {
    let mut tab = zen_agent_tui::dashboard::mcp_tab::McpTab::new();
    tab.set_servers(vec![mcp_server(
        "docs_http",
        true,
        Some("authorization_required"),
    )]);
    tab.set_authorization_status(Some(mcp_authorization("docs_http")));

    let rendered = zen_agent_tui::dashboard::mcp_tab::render_mcp_tab_lines(&tab, true).join("\n");

    assert!(rendered.contains("docs_http"));
    assert!(rendered.contains("REDACTED_AUTH"));
    assert!(rendered.contains("AUTH_MARKER"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("client_secret"));
}

#[test]
fn mcp_enable_disable_keys_queue_set_enabled_intents() {
    let mut tab = zen_agent_tui::dashboard::mcp_tab::McpTab::new();
    tab.set_servers(vec![mcp_server("docs_http", true, None)]);

    assert_eq!(
        tab.handle_key(key(KeyCode::Char('d'), KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status(
            "queued disable MCP server docs_http".to_owned()
        )
    );
    assert_eq!(
        tab.take_pending_intent().unwrap(),
        zen_agent_tui::dashboard::mcp_tab::McpIntent::SetEnabled {
            server_id: "docs_http".to_owned(),
            enabled: false,
            reason: "disabled from tui dashboard".to_owned(),
        }
    );

    assert_eq!(
        tab.handle_key(key(KeyCode::Char('e'), KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status(
            "queued enable MCP server docs_http".to_owned()
        )
    );
    assert_eq!(
        tab.take_pending_intent().unwrap(),
        zen_agent_tui::dashboard::mcp_tab::McpIntent::SetEnabled {
            server_id: "docs_http".to_owned(),
            enabled: true,
            reason: "enabled from tui dashboard".to_owned(),
        }
    );
}

#[test]
fn mcp_enter_opens_detail_and_queues_authorization_inspect() {
    let mut tab = zen_agent_tui::dashboard::mcp_tab::McpTab::new();
    tab.set_servers(vec![mcp_server("docs_http", true, None)]);

    assert_eq!(
        tab.handle_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status(
            "requested MCP authorization docs_http".to_owned()
        )
    );
    assert_eq!(
        tab.take_pending_intent().unwrap(),
        zen_agent_tui::dashboard::mcp_tab::McpIntent::InspectAuthorization {
            server_id: "docs_http".to_owned(),
        }
    );
    let rendered = zen_agent_tui::dashboard::mcp_tab::render_mcp_tab_lines(&tab, true).join("\n");
    assert!(rendered.contains("MCP Detail"));
    assert!(rendered.contains("docs_http"));
}

#[test]
fn mcp_selection_moves_between_servers() {
    let mut tab = zen_agent_tui::dashboard::mcp_tab::McpTab::new();
    tab.set_servers(vec![
        mcp_server("alpha", true, None),
        mcp_server("beta", false, None),
    ]);

    assert_eq!(
        tab.handle_key(key(KeyCode::Down, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("selected MCP server beta".to_owned())
    );
    let rendered = zen_agent_tui::dashboard::mcp_tab::render_mcp_tab_lines(&tab, true).join("\n");
    assert!(rendered.contains("> beta"));
}

#[test]
fn mcp_tab_empty_state_is_operator_readable() {
    let tab = zen_agent_tui::dashboard::mcp_tab::McpTab::new();
    let rendered = zen_agent_tui::dashboard::mcp_tab::render_mcp_tab_lines(&tab, true).join("\n");

    assert!(rendered.contains("Active: MCP"));
    assert!(rendered.contains("no MCP servers reported by service"));
}

#[test]
fn production_dashboard_mounts_channels_and_mcp_panels() {
    let source = read("src/dashboard/mod.rs");
    assert!(source.contains("DashboardPanels::operator_m5(session_id.clone(), skill_names)"));
    assert!(!source.contains("let mut panels = DashboardPanels::operator_m4(session_id.clone())"));
    assert!(!source.contains("let mut panels = DashboardPanels::operator_m3(session_id.clone())"));

    let state = zen_agent_tui::dashboard::DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        zen_agent_tui::dashboard::DashboardTab::Channels,
        None,
    );
    let panels = zen_agent_tui::dashboard::DashboardPanels::operator_m5(None, Vec::new());
    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 120, 24);

    assert!(rendered.contains("Active: Channels"));
    assert!(!rendered.contains("Channels panel will be implemented in V0.12.1-M4"));

    let mcp_state = zen_agent_tui::dashboard::DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        zen_agent_tui::dashboard::DashboardTab::Mcp,
        None,
    );
    let mcp_rendered = zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(
        &mcp_state, &panels, 120, 24,
    );
    assert!(mcp_rendered.contains("Active: MCP"));
    assert!(!mcp_rendered.contains("MCP panel will be implemented in V0.12.1-M4"));
}

#[tokio::test]
async fn mcp_enable_disable_calls_set_mcp_server_enabled() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_mcp_operator_test_server().await?;

    let rendered = zen_agent_tui::run_dashboard_mcp_script_for_test(
        endpoint.clone(),
        vec![
            zen_agent_tui::McpDashboardTestAction::DisableSelected,
            zen_agent_tui::McpDashboardTestAction::EnableSelected,
        ],
        160,
        32,
    )
    .await?;

    assert!(rendered.contains("MCP intent applied"));
    let servers = zen_agent_tui::client::list_mcp_servers(endpoint.clone()).await?;
    let server = servers
        .iter()
        .find(|server| server.server_id == "docs")
        .unwrap();
    assert!(server.enabled);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn mcp_tab_loads_server_list_when_focused() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_mcp_operator_test_server().await?;

    let rendered = zen_agent_tui::run_dashboard_mcp_script_for_test(
        endpoint.clone(),
        vec![zen_agent_tui::McpDashboardTestAction::Refresh],
        160,
        32,
    )
    .await?;

    assert!(rendered.contains("Active: MCP"));
    assert!(rendered.contains("docs"));
    assert!(!rendered.contains("MCP panel will be implemented in V0.12.1-M4"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn mcp_enter_fetches_redacted_authorization_detail() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_mcp_operator_test_server().await?;

    let rendered = zen_agent_tui::run_dashboard_mcp_script_for_test(
        endpoint.clone(),
        vec![zen_agent_tui::McpDashboardTestAction::OpenDetail],
        160,
        40,
    )
    .await?;

    assert!(rendered.contains("MCP Detail"));
    assert!(rendered.contains("redaction_marker"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("client_secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn mcp_intent_error_is_redacted() -> Result<()> {
    let mut state = zen_agent_tui::dashboard::DashboardState::new(
        "http://127.0.0.1:1?client_secret=hidden".to_owned(),
        zen_agent_tui::dashboard::DashboardTab::Mcp,
        None,
    );
    let mut panels = zen_agent_tui::dashboard::DashboardPanels::operator_m4(None);
    panels.set_mcp_intent_for_test(zen_agent_tui::dashboard::mcp_tab::McpIntent::Refresh)?;

    let result = zen_agent_tui::dashboard::dispatch_pending_mcp_intent_for_test(
        state.endpoint.clone(),
        &mut state,
        &mut panels,
    )
    .await;

    assert!(result.is_err());
    let message = result.unwrap_err().to_string();
    assert!(message.contains("REDACTED"));
    assert!(!message.contains("client_secret"));
    Ok(())
}

async fn spawn_mcp_operator_test_server() -> Result<(
    String,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-tui-mcp-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.background_scheduler_enabled = false;
    let mcp_dir = config.workspace_root.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs.toml"),
        r#"
server_id = "docs"
display_name = "Docs"
enabled = true
transport = "stdio"
command = "fake-docs"
args = ["--stdio"]
env_keys = ["DOCS_TOKEN"]
timeout_secs = 10
startup_policy = "manual"
allowed_tool_name_prefixes = ["mcp.docs."]
allowed_resource_uri_prefixes = ["mcp://docs/"]
read_only = true
"#,
    )?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    wait_for_serving(&endpoint).await?;
    Ok((endpoint, shutdown_tx, server_task))
}
