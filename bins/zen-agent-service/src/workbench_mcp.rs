//! Personal-edition workbench MCP server TOML configuration write/delete and hot-reload bridge.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::Result;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_adapters::{
    is_symlink_or_reparse_metadata, load_mcp_server_config_file, load_mcp_server_configs_from_dir,
    render_and_validate_mcp_server_toml, McpClientRouter, McpConfigLoadReport,
    McpCredentialDefinition, McpHeaderBinding, McpHttpClient, McpHttpServerConfig,
    McpOAuthCredentialPool, McpOAuthCredentialSource,
    McpOutboundPolicy, McpRoute, McpServerConfig, McpSseClient, McpSseServerConfig,
    McpToolMetadataMaps, ProviderProfileMutationError, ReloadableMcpToolMetadata,
    SqliteRuntimeStateStore,
};
use zen_agent_app::{
    digest_mcp_config, McpOperatorConfigCatalogInput, McpOperatorConfigErrorInput,
    McpOperatorConfigInput, McpOperatorOAuthRegistrationSummary, ZenAgentApp,
};
use zen_agent_domain::{CredentialReference, McpServerId, SourceTransport};
use zen_agent_ports::{McpClientPort, McpOAuthTokenStorePort};
use zen_agent_http::workbench::mcp_config::{
    WorkbenchMcpConfigControlError, WorkbenchMcpConfigControlPort, WorkbenchMcpHeaderEnvBinding,
    WorkbenchMcpServerConfigDeleteOutcome, WorkbenchMcpServerConfigSnapshot,
    WorkbenchMcpServerConfigUpsertRequest, WorkbenchMcpServerConfigView,
};

use crate::config::ResolvedServiceConfig;
use crate::grpc::credential_pool_from_config;

/// Converts an `McpConfigLoadReport` into the operator catalog input shared by
/// `ExtensionService`, `RuntimeArchitecture`, and `ControlPlaneGrpc`.
pub(crate) fn build_mcp_operator_catalog(
    mcp_report: &McpConfigLoadReport,
) -> McpOperatorConfigCatalogInput {
    McpOperatorConfigCatalogInput {
        configs: mcp_report
            .configs
            .iter()
            .map(|mcp| McpOperatorConfigInput {
                server_id: mcp.server_id.clone(),
                display_name: mcp.display_name.clone(),
                enabled: mcp.enabled,
                transport: mcp.transport.clone(),
                command: mcp.command.clone(),
                runtime_kind: mcp.runtime_kind.clone(),
                script_entrypoint: mcp.script_entrypoint.clone(),
                runtime_resolution: None,
                endpoint_url: mcp.endpoint_url.clone(),
                args: mcp.args.clone(),
                working_dir: mcp.working_dir.clone(),
                env_keys: mcp.env_keys.clone(),
                credential_ref: mcp
                    .header_bindings
                    .first()
                    .map(|binding| binding.credential_ref.clone()),
                header_ref_names: mcp
                    .header_bindings
                    .iter()
                    .map(|binding| binding.name.clone())
                    .collect(),
                credential_env_keys: mcp
                    .credential_definitions
                    .iter()
                    .map(|definition| definition.env_key.clone())
                    .collect(),
                timeout_secs: mcp.timeout_secs,
                connect_timeout_secs: mcp.connect_timeout_secs,
                request_timeout_secs: mcp.request_timeout_secs,
                tool_execution_timeout_secs: mcp.tool_execution_timeout_secs,
                max_response_bytes: mcp.max_response_bytes,
                allow_localhost: mcp.allow_localhost,
                allow_insecure_http: mcp.allow_insecure_http,
                startup_policy: mcp.startup_policy.clone(),
                allowed_tool_name_prefixes: mcp.allowed_tool_name_prefixes.clone(),
                allowed_tool_names: mcp.allowed_tool_names.clone(),
                allowed_mutation_tools: mcp.allowed_mutation_tools.clone(),
                mutation_risk_class: mcp.mutation_risk_class.clone(),
                mutation_scope: mcp.mutation_scope.clone(),
                mutation_grant_ttl_secs: mcp.mutation_grant_ttl_secs,
                mutation_max_input_bytes: mcp.mutation_max_input_bytes,
                mutation_max_output_bytes: mcp.mutation_max_output_bytes,
                allowed_resource_uri_prefixes: mcp.allowed_resource_uri_prefixes.clone(),
                read_only: mcp.read_only,
                operator_attest_read_only: mcp.operator_attest_read_only,
                trust_state: None,
                oauth_registration: mcp.oauth_registration.as_ref().map(|oauth| {
                    McpOperatorOAuthRegistrationSummary {
                        issuer: oauth.issuer.clone(),
                        client_id: oauth.client_id.clone(),
                        scopes: oauth.scopes.clone(),
                        audience: oauth.audience.clone(),
                        resource: oauth.resource.clone(),
                        grant_policy: oauth.grant_policy.clone(),
                    }
                }),
            })
            .collect(),
        errors: mcp_report
            .errors
            .iter()
            .map(|error| McpOperatorConfigErrorInput {
                file_name: error.file_name.clone(),
                reason_code: error.reason_code.clone(),
                message: error.message.clone(),
            })
            .collect(),
    }
}

pub(crate) fn build_mcp_tool_metadata_maps(
    catalog: &McpOperatorConfigCatalogInput,
) -> McpToolMetadataMaps {
    McpToolMetadataMaps {
        transports_by_server_id: catalog
            .configs
            .iter()
            .map(|config| (config.server_id.clone(), config.transport.clone()))
            .collect::<BTreeMap<_, _>>(),
        max_result_bytes_by_server_id: catalog
            .configs
            .iter()
            .map(|config| {
                (
                    config.server_id.clone(),
                    usize::try_from(config.max_response_bytes).unwrap_or(64 * 1024),
                )
            })
            .collect::<BTreeMap<_, _>>(),
        tool_execution_timeout_secs_by_server_id: catalog
            .configs
            .iter()
            .map(|config| {
                (
                    config.server_id.clone(),
                    config.tool_execution_timeout_secs,
                )
            })
            .collect::<BTreeMap<_, _>>(),
    }
}

pub(crate) fn build_mcp_http_sse_routes(
    mcp_report: &McpConfigLoadReport,
    credential_pool: Arc<dyn zen_agent_ports::CredentialPoolPort>,
    outbound_policy: McpOutboundPolicy,
) -> Result<Vec<McpRoute>> {
    let http_client = Arc::new(McpHttpClient::new_with_policy(
        mcp_report
            .configs
            .iter()
            .filter(|mcp| mcp.transport == "http")
            .map(|mcp| McpHttpServerConfig {
                server_id: mcp.server_id.clone(),
                endpoint_url: mcp.endpoint_url.clone().expect("validated http endpoint"),
                header_bindings: mcp.header_bindings.clone(),
                connect_timeout_secs: mcp.connect_timeout_secs,
                request_timeout_secs: mcp.request_timeout_secs,
                tool_execution_timeout_secs: Some(mcp.tool_execution_timeout_secs),
                allow_localhost: Some(mcp.allow_localhost),
                max_response_bytes: mcp.max_response_bytes,
            })
            .collect(),
        credential_pool.clone(),
        outbound_policy.clone(),
    )?);
    let sse_client = Arc::new(McpSseClient::new_with_credentials_and_policy(
        mcp_report
            .configs
            .iter()
            .filter(|mcp| mcp.transport == "sse")
            .map(|mcp| McpSseServerConfig {
                server_id: mcp.server_id.clone(),
                endpoint_url: mcp.endpoint_url.clone().expect("validated sse endpoint"),
                credential_ref: None,
                header_ref_names: Vec::new(),
                connect_timeout_secs: mcp.connect_timeout_secs,
                request_timeout_secs: mcp.request_timeout_secs,
                tool_execution_timeout_secs: Some(mcp.tool_execution_timeout_secs),
                allow_localhost: Some(mcp.allow_localhost),
                max_response_bytes: mcp.max_response_bytes,
            })
            .collect(),
        credential_pool,
        mcp_report
            .configs
            .iter()
            .filter(|mcp| mcp.transport == "sse")
            .map(|mcp| (mcp.server_id.clone(), mcp.header_bindings.clone()))
            .collect(),
        outbound_policy,
    )?);
    let mut routes = Vec::new();
    for config in &mcp_report.configs {
        match config.transport.as_str() {
            // Stdio stays off this context-free router. Operator catalog still lists it.
            "stdio" => {}
            "http" => routes.push(McpRoute::new(
                &config.server_id,
                "http",
                http_client.clone(),
            )),
            "sse" => routes.push(McpRoute::new(&config.server_id, "sse", sse_client.clone())),
            _ => {}
        }
    }
    Ok(routes)
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{stripped}"))
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

fn ensure_not_symlink(path: &Path) -> Result<(), WorkbenchMcpConfigControlError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if is_symlink_or_reparse_metadata(&meta) => Err(
            WorkbenchMcpConfigControlError::InvalidInput(
                "MCP config path must not be a symlink or reparse point".to_owned(),
            ),
        ),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(WorkbenchMcpConfigControlError::Unavailable(err.to_string())),
    }
}

/// Validates `server_id` and returns the contained `<workspace_root>/.zen-agent/mcp/<server_id>.toml`
/// path, rejecting symlinks / reparse points along `.zen-agent`, `.zen-agent/mcp`, and the target file.
pub fn resolve_mcp_toml_path(
    workspace_root: &Path,
    server_id: &str,
) -> Result<(PathBuf, PathBuf), WorkbenchMcpConfigControlError> {
    let valid_id = McpServerId::new(server_id.to_owned())
        .map_err(|err| WorkbenchMcpConfigControlError::InvalidInput(err.to_string()))?;
    let ws_canon = workspace_root
        .canonicalize()
        .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;
    let dot_dir = workspace_root.join(".zen-agent");
    let mcp_dir = dot_dir.join("mcp");
    ensure_not_symlink(&dot_dir)?;
    ensure_not_symlink(&mcp_dir)?;

    if mcp_dir.exists() {
        let mcp_canon = mcp_dir
            .canonicalize()
            .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;
        if !strip_verbatim_prefix(&mcp_canon).starts_with(strip_verbatim_prefix(&ws_canon)) {
            return Err(WorkbenchMcpConfigControlError::InvalidInput(
                "MCP config directory escapes workspace root".to_owned(),
            ));
        }
    } else if dot_dir.exists() {
        let dot_canon = dot_dir
            .canonicalize()
            .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;
        if !strip_verbatim_prefix(&dot_canon).starts_with(strip_verbatim_prefix(&ws_canon)) {
            return Err(WorkbenchMcpConfigControlError::InvalidInput(
                "MCP config parent directory escapes workspace root".to_owned(),
            ));
        }
    }

    let file_path = mcp_dir.join(format!("{}.toml", valid_id.as_str()));
    ensure_not_symlink(&file_path)?;
    Ok((mcp_dir, file_path))
}

fn config_to_view(cfg: &McpServerConfig) -> WorkbenchMcpServerConfigView {
    let env_by_ref: BTreeMap<&str, &str> = cfg
        .credential_definitions
        .iter()
        .map(|d| (d.credential_ref.as_str(), d.env_key.as_str()))
        .collect();
    let header_envs = cfg
        .header_bindings
        .iter()
        .filter_map(|b| {
            env_by_ref
                .get(b.credential_ref.as_str())
                .map(|env_var| WorkbenchMcpHeaderEnvBinding {
                    name: b.name.clone(),
                    env_var: (*env_var).to_owned(),
                    value_format: b.value_format.clone(),
                })
        })
        .collect();
    let network_scope = cfg.endpoint_url.as_deref().and_then(|url| {
        zen_agent_domain::normalize_mcp_network_scope(url, cfg.allow_localhost).ok()
    });
    WorkbenchMcpServerConfigView {
        server_id: cfg.server_id.clone(),
        display_name: cfg.display_name.clone(),
        enabled: cfg.enabled,
        transport: cfg.transport.clone(),
        command: cfg.command.clone(),
        args: cfg.args.clone(),
        working_dir: cfg.working_dir.clone(),
        env_vars: cfg.env_keys.clone(),
        url: cfg.endpoint_url.clone(),
        header_envs,
        allow_localhost: cfg.allow_localhost,
        allow_insecure_http: cfg.allow_insecure_http,
        network_scope,
        startup_policy: cfg.startup_policy.clone(),
        timeout_secs: cfg.timeout_secs,
        connect_timeout_secs: cfg.connect_timeout_secs,
        request_timeout_secs: cfg.request_timeout_secs,
        tool_execution_timeout_secs: cfg.tool_execution_timeout_secs,
        max_response_bytes: cfg.max_response_bytes,
        read_only: cfg.read_only,
        operator_attest_read_only: cfg.operator_attest_read_only,
        allowed_tool_names: cfg.allowed_tool_names.clone(),
        allowed_tool_name_prefixes: cfg.allowed_tool_name_prefixes.clone(),
        allowed_resource_uri_prefixes: cfg.allowed_resource_uri_prefixes.clone(),
        allowed_mutation_tools: cfg.allowed_mutation_tools.clone(),
        mutation_risk_class: cfg.mutation_risk_class.clone(),
        mutation_scope: cfg.mutation_scope.clone(),
        mutation_grant_ttl_secs: cfg.mutation_grant_ttl_secs,
        mutation_max_input_bytes: cfg.mutation_max_input_bytes,
        mutation_max_output_bytes: cfg.mutation_max_output_bytes,
    }
}

fn request_to_mcp_config(
    server_id: &str,
    request: WorkbenchMcpServerConfigUpsertRequest,
) -> McpServerConfig {
    let mut credential_definitions = Vec::new();
    let mut header_bindings = Vec::new();
    if matches!(request.transport.as_str(), "http" | "sse") {
        for binding in request.header_envs {
            let slug = binding.name.to_ascii_lowercase().replace('-', "_");
            let credential_ref = format!("mcp.workbench.{server_id}.{slug}");
            credential_definitions.push(McpCredentialDefinition {
                credential_ref: credential_ref.clone(),
                env_key: binding.env_var,
            });
            header_bindings.push(McpHeaderBinding {
                name: binding.name,
                credential_ref,
                value_format: binding.value_format,
            });
        }
    }
    McpServerConfig {
        server_id: server_id.to_owned(),
        display_name: request.display_name,
        enabled: request.enabled,
        transport: request.transport,
        command: request.command,
        runtime_kind: None,
        script_entrypoint: None,
        endpoint_url: request.url,
        args: request.args,
        working_dir: request.working_dir,
        env_keys: request.env_vars,
        header_bindings,
        credential_definitions,
        timeout_secs: request.timeout_secs,
        connect_timeout_secs: request.connect_timeout_secs,
        request_timeout_secs: request.request_timeout_secs,
        tool_execution_timeout_secs: request.tool_execution_timeout_secs,
        max_response_bytes: request.max_response_bytes,
        allow_localhost: request.allow_localhost,
        allow_insecure_http: request.allow_insecure_http,
        startup_policy: request.startup_policy,
        allowed_tool_name_prefixes: request.allowed_tool_name_prefixes,
        allowed_tool_names: request.allowed_tool_names,
        allowed_mutation_tools: request.allowed_mutation_tools,
        mutation_risk_class: request.mutation_risk_class,
        mutation_scope: request.mutation_scope,
        mutation_grant_ttl_secs: request.mutation_grant_ttl_secs,
        mutation_max_input_bytes: request.mutation_max_input_bytes,
        mutation_max_output_bytes: request.mutation_max_output_bytes,
        allowed_resource_uri_prefixes: request.allowed_resource_uri_prefixes,
        read_only: request.read_only,
        operator_attest_read_only: request.operator_attest_read_only,
        oauth_registration: None,
    }
}

fn atomic_write_toml(mcp_dir: &Path, target: &Path, content: &str) -> Result<()> {
    std::fs::create_dir_all(mcp_dir)?;
    let temp_path = mcp_dir.join(format!(".zen-agent-mcp-{}.tmp", Uuid::new_v4()));
    let write_res = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        match std::fs::rename(&temp_path, target) {
            Ok(()) => Ok(()),
            Err(err)
                if target.exists()
                    && matches!(
                        err.kind(),
                        std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::PermissionDenied
                    ) =>
            {
                let backup = mcp_dir.join(format!(".zen-agent-mcp-{}.bak", Uuid::new_v4()));
                std::fs::rename(target, &backup)?;
                if let Err(rename_err) = std::fs::rename(&temp_path, target) {
                    let _ = std::fs::rename(&backup, target);
                    return Err(rename_err.into());
                }
                let _ = std::fs::remove_file(&backup);
                Ok(())
            }
            Err(err) => Err(err.into()),
        }
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    write_res
}

pub struct ServiceWorkbenchMcpConfigControl {
    team_enforced: bool,
    workspace_root: PathBuf,
    service_config: ResolvedServiceConfig,
    store: SqliteRuntimeStateStore,
    app: Option<ZenAgentApp>,
    mcp_catalog: Arc<RwLock<McpOperatorConfigCatalogInput>>,
    mcp_client_router: Arc<McpClientRouter>,
    mcp_tool_metadata: ReloadableMcpToolMetadata,
    mcp_oauth_token_store: Arc<dyn McpOAuthTokenStorePort>,
    write_lock: Arc<tokio::sync::Mutex<()>>,
}

impl ServiceWorkbenchMcpConfigControl {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        team_enforced: bool,
        workspace_root: PathBuf,
        service_config: ResolvedServiceConfig,
        store: SqliteRuntimeStateStore,
        app: Option<ZenAgentApp>,
        mcp_catalog: Arc<RwLock<McpOperatorConfigCatalogInput>>,
        mcp_client_router: Arc<McpClientRouter>,
        mcp_tool_metadata: ReloadableMcpToolMetadata,
        mcp_oauth_token_store: Arc<dyn McpOAuthTokenStorePort>,
    ) -> Self {
        Self {
            team_enforced,
            workspace_root,
            service_config,
            store,
            app,
            mcp_catalog,
            mcp_client_router,
            mcp_tool_metadata,
            mcp_oauth_token_store,
            write_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    fn ensure_personal(&self) -> Result<(), WorkbenchMcpConfigControlError> {
        if self.team_enforced {
            return Err(WorkbenchMcpConfigControlError::Forbidden);
        }
        Ok(())
    }

    async fn reload_mcp_runtime(&self, affected_server_id: &str) -> Result<bool> {
        let _ = self.mcp_client_router.close(affected_server_id).await;
        let mcp_dir = self.workspace_root.join(".zen-agent").join("mcp");
        let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
        let catalog = build_mcp_operator_catalog(&report);
        let metadata = build_mcp_tool_metadata_maps(&catalog);

        let local_pool = Arc::new(credential_pool_from_config(
            &self.service_config,
            &report.configs,
        )?);
        let oauth_sources = catalog
            .configs
            .iter()
            .filter_map(|mcp| {
                mcp.oauth_registration.as_ref().map(|registration| {
                    let digest = digest_mcp_config(mcp);
                    Ok(McpOAuthCredentialSource {
                        credential_ref: CredentialReference::new(format!(
                            "mcp.oauth.{}",
                            mcp.server_id
                        ))?,
                        workspace_id: zen_agent_app::build_bootstrap_workspace(),
                        server_id: McpServerId::new(mcp.server_id.clone())?,
                        config_digest: digest.trim_start_matches("sha256:").to_owned(),
                        transport: if mcp.transport == "sse" {
                            SourceTransport::Sse
                        } else {
                            SourceTransport::Http
                        },
                        enabled: mcp.enabled,
                        registration: registration.clone(),
                    })
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let credential_pool = Arc::new(McpOAuthCredentialPool::new(
            local_pool,
            oauth_sources,
            Arc::new(self.store.clone()),
            Arc::new(self.store.clone()),
            self.mcp_oauth_token_store.clone(),
            Arc::new(self.store.clone()),
            Arc::new(self.store.clone()),
        )?);
        let routes = build_mcp_http_sse_routes(
            &report,
            credential_pool,
            McpOutboundPolicy::default(),
        )?;
        self.mcp_client_router.replace_routes(routes)?;
        self.mcp_tool_metadata.replace(metadata);
        *self
            .mcp_catalog
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = catalog;
        Ok(true)
    }
}

#[async_trait]
impl WorkbenchMcpConfigControlPort for ServiceWorkbenchMcpConfigControl {
    async fn get_config(
        &self,
        server_id: &str,
    ) -> Result<WorkbenchMcpServerConfigSnapshot, WorkbenchMcpConfigControlError> {
        self.ensure_personal()?;
        let (_mcp_dir, file_path) = resolve_mcp_toml_path(&self.workspace_root, server_id)?;
        if !file_path.exists() {
            return Err(WorkbenchMcpConfigControlError::NotFound);
        }
        let cfg = load_mcp_server_config_file(&file_path)
            .map_err(|err| WorkbenchMcpConfigControlError::InvalidInput(err.to_string()))?;
        let revision = self
            .store
            .get_workbench_mcp_config_revision(server_id)
            .await
            .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;
        Ok(WorkbenchMcpServerConfigSnapshot {
            server_id: server_id.to_owned(),
            revision,
            config: config_to_view(&cfg),
            hot_reloaded: None,
        })
    }

    async fn upsert_config(
        &self,
        server_id: &str,
        request: WorkbenchMcpServerConfigUpsertRequest,
    ) -> Result<WorkbenchMcpServerConfigSnapshot, WorkbenchMcpConfigControlError> {
        self.ensure_personal()?;
        let _guard = self.write_lock.lock().await;
        let (mcp_dir, file_path) = resolve_mcp_toml_path(&self.workspace_root, server_id)?;
        let current_revision = self
            .store
            .get_workbench_mcp_config_revision(server_id)
            .await
            .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;
        if request.expected_revision != current_revision {
            return Err(WorkbenchMcpConfigControlError::Conflict(format!(
                "expected revision {}, current revision {current_revision}",
                request.expected_revision
            )));
        }

        let expected_revision = request.expected_revision;
        let candidate = request_to_mcp_config(server_id, request);
        let rendered = render_and_validate_mcp_server_toml(&candidate)
            .map_err(|err| WorkbenchMcpConfigControlError::InvalidInput(err.to_string()))?;

        let prev_bytes = if file_path.exists() {
            Some(
                std::fs::read(&file_path)
                    .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?,
            )
        } else {
            None
        };

        atomic_write_toml(&mcp_dir, &file_path, &rendered)
            .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;

        let next_revision = match self
            .store
            .bump_workbench_mcp_config_revision_checked(server_id, expected_revision)
            .await
        {
            Ok(rev) => rev,
            Err(err) => {
                // Roll back TOML file on DB revision failure.
                match prev_bytes {
                    Some(bytes) => {
                        let _ = std::fs::write(&file_path, bytes);
                    }
                    None => {
                        let _ = std::fs::remove_file(&file_path);
                    }
                }
                return Err(match err {
                    ProviderProfileMutationError::RevisionConflict { .. } => {
                        WorkbenchMcpConfigControlError::Conflict(err.to_string())
                    }
                    ProviderProfileMutationError::InvalidInput(msg) => {
                        WorkbenchMcpConfigControlError::InvalidInput(msg)
                    }
                    other => WorkbenchMcpConfigControlError::Unavailable(other.to_string()),
                });
            }
        };

        let hot_reloaded = self
            .reload_mcp_runtime(server_id)
            .await
            .map_err(|err| {
                tracing::warn!(server_id, reason = %err, "failed to hot-reload MCP runtime");
                err
            })
            .unwrap_or(false);

        let saved_cfg = load_mcp_server_config_file(&file_path)
            .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;
        Ok(WorkbenchMcpServerConfigSnapshot {
            server_id: server_id.to_owned(),
            revision: next_revision,
            config: config_to_view(&saved_cfg),
            hot_reloaded: Some(hot_reloaded),
        })
    }

    async fn delete_config(
        &self,
        server_id: &str,
        expected_revision: u64,
    ) -> Result<WorkbenchMcpServerConfigDeleteOutcome, WorkbenchMcpConfigControlError> {
        self.ensure_personal()?;
        let _guard = self.write_lock.lock().await;
        let (_mcp_dir, file_path) = resolve_mcp_toml_path(&self.workspace_root, server_id)?;
        if !file_path.exists() {
            return Err(WorkbenchMcpConfigControlError::NotFound);
        }
        let current_revision = self
            .store
            .get_workbench_mcp_config_revision(server_id)
            .await
            .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;
        if expected_revision != current_revision {
            return Err(WorkbenchMcpConfigControlError::Conflict(format!(
                "expected revision {expected_revision}, current revision {current_revision}"
            )));
        }

        let prev_bytes = std::fs::read(&file_path)
            .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;
        std::fs::remove_file(&file_path)
            .map_err(|err| WorkbenchMcpConfigControlError::Unavailable(err.to_string()))?;

        if let Err(err) = self
            .store
            .delete_workbench_mcp_config_revision_checked(server_id, expected_revision)
            .await
        {
            let _ = std::fs::write(&file_path, prev_bytes);
            return Err(match err {
                ProviderProfileMutationError::RevisionConflict { .. } => {
                    WorkbenchMcpConfigControlError::Conflict(err.to_string())
                }
                other => WorkbenchMcpConfigControlError::Unavailable(other.to_string()),
            });
        }

        let revoked_grant_count = if let Some(app) = &self.app {
            let count = app
                .revoke_mcp_tool_grants_for_server(server_id)
                .await
                .unwrap_or(0);
            let _ = app.close_mcp_process_sessions().await;
            count
        } else {
            0
        };

        let hot_reloaded = self.reload_mcp_runtime(server_id).await.unwrap_or(false);
        Ok(WorkbenchMcpServerConfigDeleteOutcome {
            server_id: server_id.to_owned(),
            deleted: true,
            revoked_grant_count,
            hot_reloaded,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_adapters::{InMemoryProtectedSecretBackend, McpOAuthProtectedTokenStore};
    use zen_agent_domain::ApprovalTtlPolicy;

    fn test_service_config(profile_dir: PathBuf, workspace_root: PathBuf) -> ResolvedServiceConfig {
        ResolvedServiceConfig {
            feishu: None,
            auth: Some(zen_agent_core::AuthProfileConfig::local_dev()),
            mobile_http: None,
            local_workbench: None,
            web_retrieval: None,
            subagents: Default::default(),
            bind_address: "127.0.0.1:0".parse().unwrap(),
            database_url: "sqlite::memory:".to_owned(),
            profile_dir,
            workspace_root,
            sandbox: None,
            approval: None,
            scheduler: crate::config::default_scheduler_config(),
            background_scheduler_enabled: false,
            background_scheduler_tick_interval_ms: 1000,
            channel_delivery_ticker_enabled: false,
            channel_delivery_tick_interval_ms: 1000,
            channel_delivery_tick_batch_limit: 10,
            channel_delivery_ticker_adapter_ids: Vec::new(),
            channel_delivery_worker_lease_enabled: false,
            channel_delivery_worker_lease_ttl_ms: 1000,
            channel_delivery_worker_holder_id: "test".to_owned(),
            channel_streaming: crate::config::ResolvedChannelStreamingConfig {
                enabled: false,
                stream_update_interval_ms: 500,
                stream_min_chars_delta: 20,
                edit_failure_threshold: 3,
            },
            memory_deposition_policy: Default::default(),
            semantic_memory: Default::default(),
            history_evidence: Default::default(),
            knowledge_feedback: Default::default(),
            max_model_tool_turns: 8,
            session_tool_budget: None,
            plan_mode_default: false,
            skill_discovery_tools_enabled: true,
            skill_daily_use_ui_enabled: true,
            skill_proposal_creation_enabled: true,
            session_skill_prompt_inheritance_enabled: true,
            session_skill_cleanup_enabled: false,
            session_skill_cleanup_interval_secs: 60,
            session_skill_proposal_retention_secs: 604_800,
            session_skill_cleanup_batch_limit: 100,
            llm_compaction_policy: Default::default(),
            llm_compaction_breaker_policy: Default::default(),
            calibration_rollout_policy: None,
            semantic_fold_runtime_config: Default::default(),
            chat_model: crate::config::ResolvedChatModelConfig::stub_default(),
        }
    }

    fn base_upsert(transport: &str) -> WorkbenchMcpServerConfigUpsertRequest {
        WorkbenchMcpServerConfigUpsertRequest {
            expected_revision: 0,
            display_name: "Demo MCP".to_owned(),
            enabled: true,
            transport: transport.to_owned(),
            command: None,
            args: Vec::new(),
            working_dir: None,
            env_vars: Vec::new(),
            url: None,
            header_envs: Vec::new(),
            allow_localhost: false,
            allow_insecure_http: false,
            startup_policy: "manual".to_owned(),
            timeout_secs: 15,
            connect_timeout_secs: 5,
            request_timeout_secs: 15,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 1_048_576,
            read_only: true,
            operator_attest_read_only: false,
            allowed_tool_names: Vec::new(),
            allowed_tool_name_prefixes: Vec::new(),
            allowed_resource_uri_prefixes: Vec::new(),
            allowed_mutation_tools: Vec::new(),
            mutation_risk_class: None,
            mutation_scope: None,
            mutation_grant_ttl_secs: 86_400,
            mutation_max_input_bytes: 65_536,
            mutation_max_output_bytes: 131_072,
        }
    }

    #[tokio::test]
    async fn mcp_config_upsert_governed_write_http_route_conflict_and_delete() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile_dir = dir.path().join("profile");
        let workspace_dir = dir.path().join("workspace");
        std::fs::create_dir_all(&profile_dir)?;
        std::fs::create_dir_all(&workspace_dir)?;
        let db_path = profile_dir.join("runtime.sqlite3");
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?;
        let catalog = Arc::new(RwLock::new(McpOperatorConfigCatalogInput::default()));
        let router = Arc::new(McpClientRouter::new(Vec::new())?);
        let metadata = ReloadableMcpToolMetadata::default();
        let token_store = Arc::new(McpOAuthProtectedTokenStore::new(
            InMemoryProtectedSecretBackend::default(),
        ));

        let control = ServiceWorkbenchMcpConfigControl::new(
            false,
            workspace_dir.clone(),
            test_service_config(profile_dir, workspace_dir.clone()),
            store,
            None,
            catalog.clone(),
            router.clone(),
            metadata.clone(),
            token_store,
        );

        // 1. Read-only stdio server.
        let mut ro = base_upsert("stdio");
        ro.command = Some("npx".to_owned());
        ro.args = vec!["-y".to_owned(), "server-fs".to_owned()];
        ro.env_vars = vec!["NODE_ENV".to_owned()];
        let saved_ro = control.upsert_config("fs-ro", ro.clone()).await.unwrap();
        assert_eq!(saved_ro.revision, 1);
        assert_eq!(saved_ro.hot_reloaded, Some(true));
        let toml_path = workspace_dir.join(".zen-agent").join("mcp").join("fs-ro.toml");
        assert!(toml_path.exists());
        assert!(catalog
            .read()
            .unwrap()
            .configs
            .iter()
            .any(|c| c.server_id == "fs-ro"));
        assert_eq!(
            metadata
                .snapshot()
                .transports_by_server_id
                .get("fs-ro")
                .map(String::as_str),
            Some("stdio")
        );

        // 2. Stale revision returns Conflict.
        let conflict = control.upsert_config("fs-ro", ro).await;
        assert!(matches!(conflict, Err(WorkbenchMcpConfigControlError::Conflict(_))));

        // 3. Governed read_only = false stdio write server missing mutation_scope fails without creating file.
        let mut bad_rw = base_upsert("stdio");
        bad_rw.command = Some("node".to_owned());
        bad_rw.read_only = false;
        bad_rw.allowed_tool_names = vec!["write_file".to_owned()];
        bad_rw.allowed_mutation_tools = vec!["write_file".to_owned()];
        bad_rw.mutation_risk_class = Some("write_workspace".to_owned());
        assert!(matches!(
            control.upsert_config("fs-rw", bad_rw.clone()).await,
            Err(WorkbenchMcpConfigControlError::InvalidInput(_))
        ));
        assert!(!workspace_dir
            .join(".zen-agent")
            .join("mcp")
            .join("fs-rw.toml")
            .exists());

        // 4. Valid governed write_workspace succeeds.
        bad_rw.mutation_scope = Some("src".to_owned());
        let saved_rw = control.upsert_config("fs-rw", bad_rw).await.unwrap();
        assert_eq!(saved_rw.revision, 1);
        assert!(!saved_rw.config.read_only);
        assert_eq!(saved_rw.config.mutation_scope.as_deref(), Some("src"));

        // 5. Remote http server with header_envs + allow_localhost updates McpClientRouter immediately.
        let mut http = base_upsert("http");
        http.url = Some("http://127.0.0.1:9999/mcp".to_owned());
        http.allow_localhost = true;
        http.header_envs = vec![WorkbenchMcpHeaderEnvBinding {
            name: "Authorization".to_owned(),
            env_var: "DOCS_MCP_TOKEN".to_owned(),
            value_format: "bearer".to_owned(),
        }];
        let saved_http = control.upsert_config("docs-http", http).await.unwrap();
        assert_eq!(saved_http.revision, 1);
        assert_eq!(saved_http.config.header_envs.len(), 1);
        let http_toml = std::fs::read_to_string(
            workspace_dir
                .join(".zen-agent")
                .join("mcp")
                .join("docs-http.toml"),
        )?;
        assert!(http_toml.contains("DOCS_MCP_TOKEN"));
        assert!(router.connection_status("docs-http").await.is_ok());

        // 6. Delete removes TOML, detaches catalog/metadata/router, and GET returns NotFound.
        let deleted = control.delete_config("docs-http", 1).await.unwrap();
        assert!(deleted.deleted);
        assert!(deleted.hot_reloaded);
        assert!(!workspace_dir
            .join(".zen-agent")
            .join("mcp")
            .join("docs-http.toml")
            .exists());
        assert!(!catalog
            .read()
            .unwrap()
            .configs
            .iter()
            .any(|c| c.server_id == "docs-http"));
        assert!(router.connection_status("docs-http").await.is_err());
        assert!(matches!(
            control.get_config("docs-http").await,
            Err(WorkbenchMcpConfigControlError::NotFound)
        ));

        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn resolve_mcp_toml_path_rejects_junction_escape() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ws = dir.path().join("workspace");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(ws.join(".zen-agent"))?;
        std::fs::create_dir_all(&outside)?;
        let link = ws.join(".zen-agent").join("mcp");
        let status = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                &link.to_string_lossy(),
                &outside.to_string_lossy(),
            ])
            .status()?;
        if !status.success() {
            return Ok(());
        }
        assert!(matches!(
            resolve_mcp_toml_path(&ws, "docs"),
            Err(WorkbenchMcpConfigControlError::InvalidInput(_))
        ));
        Ok(())
    }
}
