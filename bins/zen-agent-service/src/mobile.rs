//! One process owner and one runtime for gRPC and optional mobile HTTP.
use crate::{config::ResolvedServiceConfig, grpc::ControlPlaneGrpc};
use anyhow::{Context, Result};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::mobile_access::{
    admission::McpResultAdmission,
    bindings::{load_bindings, TrustedBindingRegistry},
    oidc::{OidcConfig, OidcVerifier},
    sqlite::SqliteAccessStore,
};
use zen_agent_app::mobile_access::{
    output_presets::{load_output_presets, OutputPresetRegistry},
    outputs::RemoteOutputService,
};
use zen_agent_app::{
    mobile_access::{
        identity::AccessIdentity,
        service::{MobileAccessConfig, MobileAccessService},
    },
    CancelTurnInput,
};
use zen_agent_domain::mobile_access::OwnerKey;
#[cfg(feature = "edition-personal")]
use zen_agent_http::HttpState;
use zen_agent_ports::document_delivery::DocumentExportStorePort;
use zen_agent_ports::mobile_access::{AccessStorePort, BindingRegistryPort, OwnerStatusPort};
use zen_agent_ports::mobile_outputs::OutputStorePort;

/// Kernel-held lock, including after SIGKILL: the OS releases it when the owner exits.
pub struct ProfileOwner {
    _file: File,
}
impl ProfileOwner {
    pub fn acquire(profile: &Path) -> Result<Self> {
        std::fs::create_dir_all(profile)?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(profile.join("service-owner.lock"))?;
        file.try_lock()
            .map_err(|_| anyhow::anyhow!("profile_in_use"))?;
        Ok(Self { _file: file })
    }
}
pub(crate) struct PreparedMobile {
    pub bindings: Arc<TrustedBindingRegistry>,
    pub admission: Arc<McpResultAdmission>,
    identity: Arc<AccessIdentity>,
    owner: OwnerKey,
    output_presets: Option<OutputPresetRegistry>,
}
fn identity_config(path: &Path) -> Result<OidcConfig> {
    anyhow::ensure!(
        std::fs::metadata(path)?.len() <= 65536,
        "identity_config_too_large"
    );
    let mut c: OidcConfig = serde_json::from_slice(&std::fs::read(path)?)?;
    let root = path.parent().context("identity file has no parent")?;
    if c.member_file.is_relative() {
        c.member_file = root.join(c.member_file);
    }
    if let Some(p) = &mut c.ca_file {
        if p.is_relative() {
            *p = root.join(&*p);
        }
    }
    Ok(c)
}
impl PreparedMobile {
    pub(crate) fn load(config: &ResolvedServiceConfig) -> Result<Option<Self>> {
        if crate::team_auth::team_mode(config)? {
            return Ok(None);
        }
        let Some(c) = &config.mobile_http else {
            return Ok(None);
        };
        let oidc = identity_config(&c.identity_file)?;
        let owner = OwnerKey::new(&oidc.issuer, &oidc.subject, &oidc.instance_id)?;
        let verifier = Arc::new(OidcVerifier::new(oidc)?);
        let bindings = Arc::new(load_bindings(&c.bindings_file, &c.bindings_root)?);
        let admission = Arc::new(McpResultAdmission::new(bindings.clone()));
        let output_presets = c
            .output_presets_file
            .as_ref()
            .map(|path| load_output_presets(path, &c.bindings_root, bindings.as_ref()))
            .transpose()?;
        Ok(Some(Self {
            bindings,
            admission,
            identity: Arc::new(AccessIdentity::new(verifier.clone(), verifier)),
            owner,
            output_presets,
        }))
    }
}
pub struct ServiceComposition {
    grpc: ControlPlaneGrpc,
    mobile: Option<Arc<MobileAccessService>>,
    #[cfg(feature = "edition-personal")]
    state: Option<HttpState>,
    store: Option<Arc<SqliteAccessStore>>,
    owner: Option<OwnerKey>,
    grace: Duration,
    deadline: std::sync::Mutex<Option<tokio::time::Instant>>,
    cleanup_stop: CancellationToken,
    cleanup: Option<tokio::task::JoinHandle<()>>,
    _profile_owner: ProfileOwner,
}
impl ServiceComposition {
    pub async fn new(config: ResolvedServiceConfig) -> Result<Self> {
        let owner = ProfileOwner::acquire(&config.profile_dir)?;
        let store = Self::prepare_access_store(&config).await?;
        let grpc = ControlPlaneGrpc::new(&config).await?;
        Self::from_grpc(&config, grpc, owner, store).await
    }
    pub(crate) async fn prepare_access_store(
        config: &ResolvedServiceConfig,
    ) -> Result<Option<Arc<SqliteAccessStore>>> {
        if crate::team_auth::team_mode(config)? {
            return Ok(None);
        }
        if let Some(c) = &config.mobile_http {
            if let Some(parent) = c.access_database_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            Ok(Some(Arc::new(
                SqliteAccessStore::connect(&c.access_database_path).await?,
            )))
        } else {
            Ok(None)
        }
    }
    pub(crate) async fn from_grpc(
        config: &ResolvedServiceConfig,
        grpc: ControlPlaneGrpc,
        profile_owner: ProfileOwner,
        prepared_store: Option<Arc<SqliteAccessStore>>,
    ) -> Result<Self> {
        let stop = CancellationToken::new();
        let mut result = Self {
            grpc,
            mobile: None,
            #[cfg(feature = "edition-personal")]
            state: None,
            store: None,
            owner: None,
            grace: Duration::from_secs(30),
            deadline: std::sync::Mutex::new(None),
            cleanup_stop: stop.clone(),
            cleanup: None,
            _profile_owner: profile_owner,
        };
        if crate::team_auth::team_mode(config)? {
            return Ok(result);
        }
        if let Some(c) = &config.mobile_http {
            let setup = result
                .grpc
                .mobile_setup
                .as_ref()
                .context("missing mobile dependencies")?;
            // Approval/core migrations have already completed under the process lock.
            // The same runtime performs initialization and catalog checks; HTTP never builds another client.
            for server in setup
                .bindings
                .list()?
                .into_iter()
                .map(|b| b.server_id)
                .collect::<std::collections::BTreeSet<_>>()
            {
                let evidence = result
                    .grpc
                    .shared_app()
                    .diagnostics()
                    .check_mcp_server_for_operator(&server)
                    .await?;
                anyhow::ensure!(
                    evidence.runtime_state == "ready",
                    "mobile_mcp_startup_failed: {}",
                    evidence.reason_code
                );
                let snapshot = result
                    .grpc
                    .shared_app()
                    .extensions()
                    .current_mcp_catalog_snapshot_for_operator(server.clone())
                    .await?
                    .context("missing MCP catalog")?;
                let tools = snapshot
                    .tools
                    .into_iter()
                    .map(|t| zen_agent_ports::McpToolDescriptor {
                        name: t.name,
                        description: t.description,
                        input_schema_json: t.input_schema_json,
                        read_only: t.read_only,
                        read_only_hint: t.read_only_hint,
                    })
                    .collect::<Vec<_>>();
                setup.bindings.validate_catalog(&server, &tools)?;
            }
            // Fail closed on invalid/disabled membership before publishing readiness.
            let oidc = OidcVerifier::new(identity_config(&c.identity_file)?)?;
            anyhow::ensure!(oidc.is_enabled(&setup.owner).await?, "member_disabled");
            let store = prepared_store.context("missing prepared access store")?;
            recover_access_outputs(store.as_ref(), &setup.owner).await?;
            let document_blocked = crate::document_delivery::recover(
                store.as_ref(),
                &setup.owner,
                &result.grpc.shared_app(),
            )
            .await?;
            let mobile = MobileAccessService::new(
                MobileAccessConfig {
                    workspace_id: setup.owner.instance_id().into(),
                    workspace_root: config.workspace_root.clone(),
                    public_base_url: c.public_base_url.clone(),
                },
                setup.identity.clone(),
                setup.bindings.clone(),
                setup.admission.clone(),
                store.clone(),
                result.grpc.shared_app(),
            )?;
            let mobile = if let Some(presets) = &setup.output_presets {
                let configured_model = match &config.chat_model {
                    crate::config::ResolvedChatModelConfig::Stub { .. } => {
                        serde_json::json!({"provider":"stub","model":"stub"})
                    }
                    crate::config::ResolvedChatModelConfig::OpenAiCompatible { model, .. } => {
                        serde_json::json!({"provider":"openai-compatible","model":model})
                    }
                };
                let outputs = Arc::new(RemoteOutputService::from_access(
                    &mobile,
                    store.clone(),
                    presets.clone(),
                    Some(configured_model),
                )?);
                mobile.with_outputs(outputs)
            } else {
                mobile
            };
            let documents = crate::document_delivery::assemble(
                c.document_delivery.as_ref(),
                &mobile,
                store.clone(),
                &setup.owner,
                document_blocked,
            )
            .await;
            let mobile = Arc::new(mobile.with_documents(documents));
            #[cfg(feature = "edition-personal")]
            let state = {
                let state = HttpState::new(mobile.clone()).with_app(result.grpc.shared_app());
                state.set_ready(false);
                state
            };
            let cleanup_store = store.clone();
            let cleanup_owner = setup.owner.clone();
            result.cleanup = Some(tokio::spawn(async move {
                let mut ticks = tokio::time::interval(Duration::from_secs(60));
                ticks.tick().await;
                loop {
                    tokio::select! { biased; _=stop.cancelled()=>break, _=ticks.tick()=>{
                        if let Err(error)=cleanup_store.cleanup_expired(&cleanup_owner,time::OffsetDateTime::now_utc(),100).await { tracing::warn!(code=%error.code,"access receipt cleanup failed"); }
                        if let Err(error)=cleanup_store.reconcile(&cleanup_owner).await { tracing::warn!(code=%error.code,"document retention cleanup failed"); }
                    } }
                }
            }));
            result.mobile = Some(mobile);
            #[cfg(feature = "edition-personal")]
            {
                result.state = Some(state);
            }
            result.store = Some(store);
            result.owner = Some(setup.owner.clone());
            result.grace = Duration::from_secs(c.shutdown_grace_seconds);
        }
        Ok(result)
    }
    pub fn grpc(&self) -> &ControlPlaneGrpc {
        &self.grpc
    }
    pub fn mobile(&self) -> Option<&Arc<MobileAccessService>> {
        self.mobile.as_ref()
    }
    #[cfg(feature = "edition-personal")]
    pub(crate) fn state(&self) -> Option<HttpState> {
        self.state.clone()
    }
    pub(crate) fn ready(&self) {
        #[cfg(feature = "edition-personal")]
        if let Some(s) = &self.state {
            s.set_ready(true);
        }
    }
    pub(crate) fn stop_ingress(&self) {
        self.shutdown_deadline();
        if let Some(gate) = self.grpc.shared_app().tool_execution_gate() {
            gate.close();
        }
        #[cfg(feature = "edition-personal")]
        if let Some(s) = &self.state {
            s.set_ready(false);
        }
        if let Some(m) = &self.mobile {
            if let Ok(documents) = m.documents() {
                documents.supervisor().request_stop();
            }
            m.remote_sessions().supervisor().close();
            m.events().close();
        }
        self.cleanup_stop.cancel();
    }
    pub(crate) fn shutdown_deadline(&self) -> tokio::time::Instant {
        *self
            .deadline
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_or_insert_with(|| tokio::time::Instant::now() + self.grace)
    }
    pub(crate) async fn drain_mobile(&self) -> Result<()> {
        self.stop_ingress();
        let deadline = self.shutdown_deadline();
        let (Some(m), Some(store), Some(owner)) = (&self.mobile, &self.store, &self.owner) else {
            match tokio::time::timeout_at(
                deadline,
                self.grpc.shared_app().close_mcp_process_sessions(),
            )
            .await
            {
                Ok(result) => result?,
                Err(_) => tracing::warn!(reason_code = "mcp.shutdown.timeout"),
            }
            return Ok(());
        };
        // Request actual core cancellation, then keep supervising until completion or the deadline.
        let mut cancels = tokio::task::JoinSet::new();
        for r in store.blocked_admissions(owner).await? {
            if r.status.is_active() {
                let app = self.grpc.shared_app();
                cancels.spawn(async move {
                    app.session()
                        .cancel_turn(CancelTurnInput {
                            session_id: r.session_id,
                            turn_id: r.turn_id,
                            reason: "service shutdown".into(),
                            request_id: uuid::Uuid::new_v4().to_string(),
                        })
                        .await
                });
            }
        }
        let remote = async {
            m.events().drain().await;
            m.remote_sessions().supervisor().drain().await;
            while cancels.join_next().await.is_some() {}
            if let Some(gate) = self.grpc.shared_app().tool_execution_gate() {
                gate.drain().await;
            }
        };
        let documents = m.documents()?;
        let app = self.grpc.shared_app();
        let (_, document_stopped, mcp) = tokio::join!(
            tokio::time::timeout_at(deadline, remote),
            crate::document_delivery::stop_documents(store.as_ref(), owner, documents, deadline),
            tokio::time::timeout_at(deadline, app.close_mcp_process_sessions())
        );
        document_stopped?;
        if let Ok(result) = mcp {
            result?;
        } else {
            tracing::warn!(reason_code = "mcp.shutdown.timeout");
        }
        // Ending local supervision is not evidence that a remote operation stopped.
        // CAS fences the still-running coordinator so a late completion cannot overwrite uncertainty.
        store.interrupt_current_epoch(owner).await?;
        Ok(())
    }
    pub(crate) async fn finish(&mut self) -> Result<()> {
        self.cleanup_stop.cancel();
        if let Some(task) = self.cleanup.take() {
            tokio::time::timeout(Duration::from_secs(6), task).await??;
        }
        if let Some(store) = &self.store {
            tokio::time::timeout(Duration::from_secs(6), store.close()).await?;
        }
        Ok(())
    }
    pub async fn shutdown(mut self) -> Result<()> {
        self.drain_mobile().await?;
        self.finish().await
    }
}

/// This is an operator declaration, not an automatic proof of external quiescence.
/// No runtime, model, tool, network verification, or HTTP capability is created.
pub async fn confirm_remote_stop(profile_dir: PathBuf, turn: &str, reason: &str) -> Result<()> {
    let _owner = ProfileOwner::acquire(&profile_dir)?;
    let config = crate::config::resolve_service_config(None, None, Some(profile_dir))?;
    let c = config.mobile_http.context("mobile HTTP is disabled")?;
    let identity = identity_config(&c.identity_file)?;
    let owner = OwnerKey::new(identity.issuer, identity.subject, identity.instance_id)?;
    let store = SqliteAccessStore::connect(&c.access_database_path).await?;
    store.confirm_stopped(&owner, turn, reason).await?;
    store.close().await;
    Ok(())
}
pub async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("install SIGTERM handler");
        tokio::select! {_=tokio::signal::ctrl_c()=>{},_=term.recv()=>{}}
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Explicit local operator approval of one configured, bound read-only HTTP source.
/// Holds the process lock, invokes no model/remote endpoint, and uses the existing trust store.
pub async fn approve_readonly_http_mcp(profile_dir: PathBuf, server_id: &str) -> Result<()> {
    use zen_agent_domain::{
        ApprovalTtlPolicy, CredentialScope, ExternalSourceId, ExternalSourceKind,
        ExternalSourceTrustPolicy, ExternalSourceTrustPolicyId, ExternalSourceTrustReadinessState,
        SecretInjectionMode, SourceDiagnosticsVisibility, SourceTransport, ToolPermissionLevel,
    };
    use zen_agent_ports::ExternalSourceTrustPolicyStorePort;
    let _owner = ProfileOwner::acquire(&profile_dir)?;
    let config = crate::config::resolve_service_config(None, None, Some(profile_dir))?;
    let mobile = config
        .mobile_http
        .as_ref()
        .context("mobile HTTP is disabled")?;
    let bindings = load_bindings(&mobile.bindings_file, &mobile.bindings_root)?;
    anyhow::ensure!(
        bindings.list()?.iter().any(|b| b.server_id == server_id),
        "mcp_source_not_bound"
    );
    let report = zen_agent_adapters::load_mcp_server_configs_from_dir(
        &config.workspace_root.join(".zen-agent/mcp"),
    )?;
    anyhow::ensure!(report.errors.is_empty(), "invalid_mcp_configuration");
    let source = report
        .configs
        .iter()
        .find(|c| c.server_id == server_id)
        .context("mcp_source_not_configured")?;
    anyhow::ensure!(
        source.enabled && source.transport == "http" && source.read_only,
        "mcp_source_not_readonly_http"
    );
    let store = match (&config.sandbox, &config.approval) {
        (None, None) => {
            zen_agent_adapters::SqliteRuntimeStateStore::connect_v0200_fenced(
                &crate::grpc::sqlite_database_path(&config.database_url)?,
                ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
            )
            .await?
        }
        (Some(_), Some(a)) => {
            zen_agent_adapters::SqliteRuntimeStateStore::connect_v0200_fenced(
                &crate::grpc::sqlite_database_path(&config.database_url)?,
                ApprovalTtlPolicy::new(
                    a.request_ttl_seconds,
                    a.session_grant_ttl_seconds,
                    a.exact_rule_grant_ttl_seconds,
                )?,
            )
            .await?
        }
        _ => anyhow::bail!("sandbox and approval profiles must be configured together"),
    };
    store
        .upsert_trust_policy(ExternalSourceTrustPolicy::new(
            ExternalSourceTrustPolicyId(uuid::Uuid::new_v4()),
            ExternalSourceKind::Mcp,
            ExternalSourceId::new(format!("mcp.{server_id}"))?,
            vec![CredentialScope::Mcp],
            vec![ToolPermissionLevel::Read],
            vec![SourceTransport::Http],
            true,
            false,
            SecretInjectionMode::EnvReferenceOnly,
            SourceDiagnosticsVisibility::RedactedSummary,
            None,
            Some("default-redaction".into()),
            ExternalSourceTrustReadinessState::Trusted,
        )?)
        .await?;
    println!("explicit read-only HTTP MCP approval saved");
    Ok(())
}

/// Called at startup after the profile lock, before ingress is marked ready.
pub async fn recover_access_outputs(store: &SqliteAccessStore, owner: &OwnerKey) -> Result<()> {
    store.recover_previous_epochs(owner).await?;
    store.reconcile_outputs(owner).await?;
    Ok(())
}
