#[path = "support/fixture_database.rs"]
mod fixture_database;
use fixture_database::fixture_database_url;
use anyhow::Result;
use zen_agent_domain::*;
use zen_agent_ports::*;
use zen_agent_proto::control::*;
#[path = "../../../crates/zen-agent-adapters/tests/support/zenkb_http.rs"]
mod support;
use support::HttpCase;
fn request() -> UpsertExternalSourceTrustPolicyRequest {
    UpsertExternalSourceTrustPolicyRequest {
        source_kind: "knowledge".into(),
        source_id: "zenkb-local".into(),
        allowed_credential_scopes: vec!["knowledge".into()],
        allowed_tool_permission_levels: vec!["read".into()],
        allowed_transports: vec!["http".into()],
        allow_network_egress: true,
        allow_local_process: false,
        secret_injection_mode: "env_reference_only".into(),
        diagnostics_visibility: "redacted_summary".into(),
        readiness_state: "trusted".into(),
    }
}
#[tokio::test]
async fn knowledge_trust_requires_exact_profile_anchor_and_permission() -> Result<()> {
    let c = HttpCase::start().await?;
    let parsed =
        zen_agent_adapters::parse_zenkb_configs(&c.profile_path(), c.scope().authorization_root())?;
    let policy = zen_agent_service::knowledge_policy::build_zenkb_trust_policy(
        request(),
        &parsed.profile_authorizations,
    )?;
    assert_eq!(policy.policy_id, c.config.trust_policy_ref);
    for mode in 0..9 {
        let mut q = request();
        match mode {
            0 => q.source_id = "unknown".into(),
            1 => q.source_kind = "provider".into(),
            2 => q.allowed_credential_scopes = vec!["mcp".into()],
            3 => q.allowed_tool_permission_levels.push("write".into()),
            4 => q.allowed_transports = vec!["stdio".into()],
            5 => q.allow_network_egress = false,
            6 => q.allow_local_process = true,
            7 => q.secret_injection_mode = "raw".into(),
            _ => q.readiness_state = "blocked".into(),
        };
        assert!(
            zen_agent_service::knowledge_policy::build_zenkb_trust_policy(
                q,
                &parsed.profile_authorizations
            )
            .is_err()
        );
    }
    assert_eq!(c.request_count(), 0);
    c.close().await
}
#[tokio::test]
async fn service_runtime_registers_http_without_active_network_and_supports_tool_search(
) -> Result<()> {
    let c = HttpCase::start().await?;
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.profile_dir = c.profile_path();
    config.workspace_root = c.scope().authorization_root().to_path_buf();
    let runtime = zen_agent_service::config::load_service_knowledge_runtime(
        &config,
        c.trust.clone(),
        c.credentials.clone(),
        c.trust.clone(),
    )?;
    assert_eq!(runtime.zenkb_authorizations.len(), 1);
    assert_eq!(runtime.deps.configured_backend_ids(), vec![c.backend_id()]);
    assert_eq!(c.request_count(), 0);
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(config.workspace_root)
        .with_knowledge_deps(runtime.deps)
        .build_app()
        .await?;
    let session = app.session().start_session().await?;
    let context = ToolExecutionContext {
        workspace_id: session.workspace_id,
        session_id: session.session_id,
        task_id: uuid::Uuid::new_v4().to_string(),
        authorization_root: session.authorization_root,
        working_directory: session.working_directory,
        sandbox_profile: SandboxProfile::knowledge_configured(),
    };
    let harness = zen_agent_app::retrieval_test_support::KnowledgeToolHarness::new(&app);
    let mut restricted = context.clone();
    restricted.sandbox_profile = SandboxProfile::filesystem_read();
    assert!(harness
        .search(&restricted, r#"{"query":"质保维修"}"#, c.deadline())
        .await
        .is_err());
    assert_eq!(c.request_count(), 0);
    let result = harness
        .search(&context, r#"{"query":"璐ㄤ繚缁翠慨"}"#, c.deadline())
        .await?;
    assert_eq!(result.hits.len(), 1);
    c.close().await
}
#[tokio::test]
async fn capabilities_readiness_rechecks_current_credential_and_trust_without_network() -> Result<()>
{
    let c = HttpCase::start().await?;
    *c.credentials.token.write().unwrap() = None;
    assert!(c.retriever().capabilities().await.is_err());
    *c.credentials.token.write().unwrap() = Some("synthetic-zenkb-client-key".into());
    let mut policy = support::trusted_policy(&c.config)?;
    policy.readiness_state = ExternalSourceTrustReadinessState::Blocked;
    c.trust.upsert_trust_policy(policy).await?;
    assert!(c.retriever().capabilities().await.is_err());
    assert_eq!(c.request_count(), 0);
    assert_eq!(
        c.credentials
            .resolutions
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    c.close().await
}
#[tokio::test]
async fn grpc_external_source_trust_knowledge_uses_real_assembly_and_fixed_policy_id() -> Result<()>
{
    use zen_agent_proto::control::diagnostics_control_client::DiagnosticsControlClient;
    let c = HttpCase::start().await?;
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::create_dir_all(layout.profile_dir.join("knowledge"))?;
    let env_key = format!("ZENKB_M4_SERVICE_{}", uuid::Uuid::new_v4().simple());
    assert!(std::env::var_os(&env_key).is_none());
    std::env::set_var(&env_key, "synthetic-zenkb-client-key");
    struct EnvGuard(String);
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            std::env::remove_var(&self.0);
        }
    }
    let _env_guard = EnvGuard(env_key.clone());
    let text = std::fs::read_to_string(c.profile_path().join("knowledge/kb.toml"))?
        .replace("ZENKB_LOCAL_KEY", &env_key);
    std::fs::write(layout.profile_dir.join("knowledge/kb.toml"), text)?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.scheduler.enabled = false;
    config.channel_delivery_ticker_enabled = false;
    let database_url = config.database_url.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(
        zen_agent_service::grpc::serve_with_listener_shutdown_and_config(listener, config, async {
            let _ = rx.await;
        }),
    );
    let mut knowledge =
        zen_agent_proto::control::knowledge_control_client::KnowledgeControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let before = knowledge
        .check_knowledge_backend(CheckKnowledgeBackendRequest {
            backend_id: "zenkb-local".into(),
        })
        .await?
        .into_inner()
        .evidence
        .unwrap();
    assert_ne!(before.reason_code, "knowledge.backend.check_ready");
    assert_eq!(c.request_count(), 0);
    let mut client = DiagnosticsControlClient::connect(endpoint).await?;
    let first = client
        .upsert_external_source_trust_policy(request())
        .await?
        .into_inner()
        .policy
        .unwrap();
    let second = client
        .upsert_external_source_trust_policy(request())
        .await?
        .into_inner()
        .policy
        .unwrap();
    assert_eq!(first.source_id, second.source_id);
    let url = fixture_database_url(&database_url).await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let policy = store
        .get_trust_policy_for_source(
            ExternalSourceKind::Knowledge,
            &ExternalSourceId::new("zenkb-local")?,
        )
        .await?
        .unwrap();
    assert_eq!(policy.policy_id, c.config.trust_policy_ref);
    let mut invalid = request();
    invalid.allowed_credential_scopes = vec!["provider".into()];
    assert_eq!(
        client
            .upsert_external_source_trust_policy(invalid)
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    let ready = knowledge
        .check_knowledge_backend(CheckKnowledgeBackendRequest {
            backend_id: "zenkb-local".into(),
        })
        .await?
        .into_inner()
        .evidence
        .unwrap();
    assert_eq!(ready.reason_code, "knowledge.backend.check_ready");
    assert_eq!(c.request_count(), 2);
    assert!(c.requests().iter().all(|r| r.authorization_matches));
    let _ = tx.send(());
    server.await??;
    assert_eq!(c.request_count(), 2);
    c.close().await
}
