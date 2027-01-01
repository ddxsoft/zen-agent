//! Personal-edition workbench ZenKB settings, secret masking, and hot-reload bridge.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::secret_backend::DynProtectedSecretBackend;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_adapters::{
    load_knowledge_backend_configs_with_dependencies, normalize_workbench_zenkb_endpoint,
    ProviderProfileMutationError, SqliteRuntimeStateStore, StaticKnowledgeBackendRegistry,
    StoredWorkbenchZenKbConfig, StoredZenKbRetrievalConfig, ValidatedZenKbConfig,
    ZenKbKnowledgeBackendChecker, ZenKbKnowledgeRetriever, ZenKbProbeTransport,
};
use zen_agent_app::{
    KnowledgeOperatorCatalogInput, KnowledgeOperatorSourceInput, KnowledgePromptRetrievalOverrides,
    ReloadableKnowledgeRuntime, RuntimeKnowledgeDeps, RuntimeKnowledgeOperatorDeps,
};
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialSource, CredentialState,
    ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy, ExternalSourceTrustPolicyId,
    ExternalSourceTrustReadinessState, KnowledgeAdapterKind, KnowledgeBackendAccessPolicy,
    KnowledgeBackendCapabilities, KnowledgeBackendDescriptor, KnowledgeBackendId,
    KnowledgeBackendLocation, KnowledgeBackendPolicy, KnowledgeBackendSourceScope,
    KnowledgePromptRetrievalPolicy, KnowledgeReasonCode, KnowledgeRequestScope, KnowledgeTitle,
    KnowledgeUri, SecretInjectionMode, SourceDiagnosticsVisibility, SourceTransport,
    ToolPermissionLevel,
};
use zen_agent_http::workbench::zenkb::{
    WorkbenchZenKbCollectionItem, WorkbenchZenKbCollectionsOutcome, WorkbenchZenKbConfigSnapshot,
    WorkbenchZenKbConfigUpdateRequest, WorkbenchZenKbConfigView, WorkbenchZenKbControlError,
    WorkbenchZenKbControlPort, WorkbenchZenKbRetrievalConfig, WorkbenchZenKbTestOutcome,
    WorkbenchZenKbTestRequest,
};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialMetadataSnapshot, CredentialPoolPort,
    CredentialReadinessQuery, CredentialReadinessSnapshot, ExternalSourceTrustPolicyStorePort,
    KnowledgeBackendCheckPort, KnowledgeCheckProbe, ResolvedCredentialSecret,
};
use zeroize::Zeroizing;

pub const WORKBENCH_ZENKB_BACKEND_ID: &str = "zenkb-workbench";
pub const WORKBENCH_ZENKB_CREDENTIAL_REF: &str = "knowledge.zenkb.workbench";
pub const WORKBENCH_ZENKB_SECRET_ACCOUNT: &str = "zen-agent/workbench/zenkb/default";

pub(crate) fn provider_secret_account(profile_name: &str) -> String {
    format!("zen-agent/workbench/provider/{profile_name}")
}

/// Produces a redacted preview such as `sk-...89ab` without exposing raw secrets.
pub(crate) fn mask_secret_hint(secret: &str) -> String {
    let trimmed = secret.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() >= 8 {
        let prefix: String = chars
            .iter()
            .take(3)
            .take_while(|c| c.is_ascii_alphanumeric() || **c == '-' || **c == '_')
            .collect();
        let suffix: String = chars[chars.len() - 4..].iter().collect();
        format!("{prefix}...{suffix}")
    } else if chars.len() >= 4 {
        let suffix: String = chars[chars.len() - 2..].iter().collect();
        format!("***{suffix}")
    } else {
        "***".to_owned()
    }
}

struct CompositeKnowledgeBackendChecker {
    workbench: Option<(KnowledgeBackendId, Arc<dyn KnowledgeBackendCheckPort>)>,
    static_checker: Arc<dyn KnowledgeBackendCheckPort>,
}

#[async_trait]
impl KnowledgeBackendCheckPort for CompositeKnowledgeBackendChecker {
    async fn check_backend(
        &self,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeCheckProbe> {
        if let Some((wb_id, wb_checker)) = &self.workbench {
            if wb_id == backend_id {
                return wb_checker.check_backend(scope, backend_id).await;
            }
        }
        self.static_checker.check_backend(scope, backend_id).await
    }
}

struct WorkbenchKnowledgeCredentialPool {
    base: Arc<dyn CredentialPoolPort>,
    secret_backend: Arc<dyn DynProtectedSecretBackend>,
    auth_mode: String,
    api_key_env: Option<String>,
}

impl WorkbenchKnowledgeCredentialPool {
    fn is_workbench_ref(reference: &CredentialReference) -> bool {
        reference.as_str() == WORKBENCH_ZENKB_CREDENTIAL_REF
    }

    async fn resolve_workbench_secret_with_source(
        &self,
    ) -> Result<Option<(Zeroizing<String>, CredentialSource)>> {
        match self.auth_mode.as_str() {
            "bearer_secret" => Ok(self
                .secret_backend
                .get_secret(WORKBENCH_ZENKB_SECRET_ACCOUNT)
                .await?
                .map(|s| Zeroizing::new(s.trim().to_owned()))
                .filter(|s| !s.is_empty())
                .map(|s| (s, CredentialSource::LocalEncryptedStore))),
            "bearer_env" => {
                if let Some(env_name) = self.api_key_env.as_deref() {
                    if let Some(value) = std::env::var(env_name)
                        .ok()
                        .map(|s| Zeroizing::new(s.trim().to_owned()))
                        .filter(|s| !s.is_empty())
                    {
                        return Ok(Some((value, CredentialSource::Env)));
                    }
                }
                Ok(self
                    .secret_backend
                    .get_secret(WORKBENCH_ZENKB_SECRET_ACCOUNT)
                    .await?
                    .map(|s| Zeroizing::new(s.trim().to_owned()))
                    .filter(|s| !s.is_empty())
                    .map(|s| (s, CredentialSource::LocalEncryptedStore)))
            }
            _ => Ok(None),
        }
    }
}

#[async_trait]
impl CredentialPoolPort for WorkbenchKnowledgeCredentialPool {
    async fn resolve_secret(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret> {
        if Self::is_workbench_ref(&request.credential_ref) {
            let (secret, _) = self
                .resolve_workbench_secret_with_source()
                .await?
                .ok_or_else(|| anyhow!("knowledge.credential_missing"))?;
            return Ok(ResolvedCredentialSecret::new(secret.as_str().to_owned()));
        }
        self.base.resolve_secret(request).await
    }

    async fn get_metadata(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        if Self::is_workbench_ref(&request.credential_ref) {
            let resolved = self.resolve_workbench_secret_with_source().await?;
            let (secret_present, source) = match resolved {
                Some((_, source)) => (true, source),
                None => (
                    false,
                    if self.auth_mode == "bearer_secret" {
                        CredentialSource::LocalEncryptedStore
                    } else {
                        CredentialSource::Env
                    },
                ),
            };
            return Ok(Some(CredentialMetadataSnapshot {
                credential_ref: request.credential_ref,
                kind: CredentialKind::BearerToken,
                scope: CredentialScope::Knowledge,
                source,
                state: if secret_present {
                    CredentialState::Configured
                } else {
                    CredentialState::Missing
                },
                redaction_marker: "redacted".to_owned(),
                missing_env_key: self.api_key_env.clone(),
                last_checked_at: time::OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)
                    .ok(),
                rotation_hint: None,
                reason_code: None,
            }));
        }
        self.base.get_metadata(request).await
    }

    async fn list_metadata(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        let mut items = self.base.list_metadata(query.clone()).await?;
        if query.scope.is_none_or(|s| s == CredentialScope::Knowledge) {
            if let Some(meta) = self
                .get_metadata(CredentialLookupRequest {
                    credential_ref: CredentialReference::new(WORKBENCH_ZENKB_CREDENTIAL_REF)?,
                })
                .await?
            {
                items.push(meta);
            }
        }
        Ok(items)
    }

    async fn readiness_snapshot(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        self.base.readiness_snapshot(query).await
    }
}

pub struct ServiceWorkbenchZenKbControl {
    team_enforced: bool,
    profile_dir: PathBuf,
    workspace_root: PathBuf,
    store: SqliteRuntimeStateStore,
    secret_backend: Arc<dyn DynProtectedSecretBackend>,
    base_credentials: Arc<dyn CredentialPoolPort>,
    knowledge_runtime: Arc<ReloadableKnowledgeRuntime>,
    reload_lock: Arc<tokio::sync::Mutex<()>>,
}

impl ServiceWorkbenchZenKbControl {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        team_enforced: bool,
        profile_dir: PathBuf,
        workspace_root: PathBuf,
        store: SqliteRuntimeStateStore,
        secret_backend: Arc<dyn DynProtectedSecretBackend>,
        base_credentials: Arc<dyn CredentialPoolPort>,
        knowledge_runtime: Arc<ReloadableKnowledgeRuntime>,
    ) -> Self {
        Self {
            team_enforced,
            profile_dir,
            workspace_root,
            store,
            secret_backend,
            base_credentials,
            knowledge_runtime,
            reload_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    fn ensure_personal(&self) -> Result<(), WorkbenchZenKbControlError> {
        if self.team_enforced {
            Err(WorkbenchZenKbControlError::Forbidden)
        } else {
            Ok(())
        }
    }

    fn default_stored_config() -> StoredWorkbenchZenKbConfig {
        StoredWorkbenchZenKbConfig {
            revision: 0,
            enabled: false,
            base_url: String::new(),
            auth_mode: "bearer_env".to_owned(),
            api_key_env: Some("ZENKB_API_KEY".to_owned()),
            secret_hint: None,
            default_kb_ids: Vec::new(),
            retrieval: StoredZenKbRetrievalConfig::default(),
            expected_instance_id: None,
            allowed_addresses: Vec::new(),
            trust_policy_ref: None,
            updated_at: String::new(),
        }
    }

    fn view_from_stored(cfg: &StoredWorkbenchZenKbConfig) -> WorkbenchZenKbConfigView {
        WorkbenchZenKbConfigView {
            enabled: cfg.enabled,
            base_url: cfg.base_url.clone(),
            auth_mode: cfg.auth_mode.clone(),
            api_key_env: cfg.api_key_env.clone(),
            has_secret: cfg.secret_hint.is_some(),
            secret_hint: cfg.secret_hint.clone(),
            default_kb_ids: cfg.default_kb_ids.clone(),
            retrieval: WorkbenchZenKbRetrievalConfig {
                mode: cfg.retrieval.mode.clone(),
                top_k: cfg.retrieval.top_k,
                score_threshold: cfg.retrieval.score_threshold,
                timeout_ms: cfg.retrieval.timeout_ms,
                include_citations: cfg.retrieval.include_citations,
            },
            expected_instance_id: cfg.expected_instance_id.map(|id| id.to_string()),
        }
    }

    async fn resolve_effective_bearer_token(
        &self,
        auth_mode: &str,
        api_key_env: Option<&str>,
        inline_api_key: Option<&str>,
    ) -> Result<Option<Zeroizing<String>>> {
        if let Some(inline) = inline_api_key {
            let trimmed = inline.trim();
            if !trimmed.is_empty() {
                return Ok(Some(Zeroizing::new(trimmed.to_owned())));
            }
        }
        match auth_mode {
            "bearer_secret" => Ok(self
                .secret_backend
                .get_secret(WORKBENCH_ZENKB_SECRET_ACCOUNT)
                .await?
                .map(|s| Zeroizing::new(s.trim().to_owned()))
                .filter(|s| !s.is_empty())),
            "bearer_env" => {
                if let Some(env_name) = api_key_env {
                    if let Some(value) = std::env::var(env_name)
                        .ok()
                        .map(|s| Zeroizing::new(s.trim().to_owned()))
                        .filter(|s| !s.is_empty())
                    {
                        return Ok(Some(value));
                    }
                }
                Ok(self
                    .secret_backend
                    .get_secret(WORKBENCH_ZENKB_SECRET_ACCOUNT)
                    .await?
                    .map(|s| Zeroizing::new(s.trim().to_owned()))
                    .filter(|s| !s.is_empty()))
            }
            _ => Ok(None),
        }
    }

    async fn upsert_workbench_trust_policy(&self, policy_id: Uuid) -> Result<()> {
        let policy = ExternalSourceTrustPolicy::new(
            ExternalSourceTrustPolicyId(policy_id),
            ExternalSourceKind::Knowledge,
            ExternalSourceId::new(WORKBENCH_ZENKB_BACKEND_ID)?,
            vec![CredentialScope::Knowledge],
            vec![ToolPermissionLevel::Read],
            vec![SourceTransport::Http],
            true,
            false,
            SecretInjectionMode::EnvReferenceOnly,
            SourceDiagnosticsVisibility::RedactedSummary,
            None,
            None,
            ExternalSourceTrustReadinessState::Trusted,
        )?;
        self.store.upsert_trust_policy(policy).await?;
        Ok(())
    }

    async fn reload_knowledge_runtime(
        &self,
        active_cfg: Option<&StoredWorkbenchZenKbConfig>,
    ) -> Result<bool> {
        let trust_store: Arc<dyn zen_agent_ports::ExternalSourceTrustPolicyStorePort> =
            Arc::new(self.store.clone());
        let report = load_knowledge_backend_configs_with_dependencies(
            &self.profile_dir,
            &self.workspace_root,
            self.base_credentials.clone(),
            trust_store.clone(),
        )?;
        let canonical_root = std::fs::canonicalize(&self.workspace_root)?;
        let mut registrations = report.registrations;
        let mut allowed_backend_ids = report.allowed_backend_ids;
        let mut sources: Vec<KnowledgeOperatorSourceInput> = report
            .source_evidence
            .into_iter()
            .map(|source| KnowledgeOperatorSourceInput {
                backend_id: source.backend_id,
                source_scope: source.source_scope,
                source_label: source.source_label,
                state: source.state,
                final_source: source.final_source,
                shadowed_sources: source.shadowed_sources,
                enabled: source.enabled,
                required: source.required,
                prompt_retrieval: source.prompt_retrieval,
                reason_code: source.reason_code,
            })
            .collect();

        let workbench_id = KnowledgeBackendId::new(WORKBENCH_ZENKB_BACKEND_ID)?;
        let mut authorizations = report.zenkb_authorizations;
        let mut workbench_checker: Option<(
            KnowledgeBackendId,
            Arc<dyn KnowledgeBackendCheckPort>,
        )> = None;
        let mut workbench_attached = false;
        let mut prompt_overrides = None;

        if let Some(cfg) = active_cfg {
            prompt_overrides = Some(KnowledgePromptRetrievalOverrides {
                top_k: Some(cfg.retrieval.top_k.clamp(1, 20)),
                timeout_ms: Some(
                    i64::try_from(cfg.retrieval.timeout_ms.clamp(100, 60_000)).unwrap_or(10_000),
                ),
                score_threshold: Some(cfg.retrieval.score_threshold.clamp(0.0, 1.0)),
                include_citations: Some(cfg.retrieval.include_citations),
            });

            if cfg.enabled
                && !cfg.base_url.trim().is_empty()
                && !cfg.default_kb_ids.is_empty()
                && !cfg.allowed_addresses.is_empty()
            {
                if let Some(expected_instance_id) = cfg.expected_instance_id {
                    let collection_ids: Vec<Uuid> = cfg
                        .default_kb_ids
                        .iter()
                        .filter_map(|id| Uuid::parse_str(id).ok())
                        .filter(|id| !id.is_nil())
                        .collect();
                    let unique_collections: BTreeSet<Uuid> =
                        collection_ids.iter().copied().collect();
                    if !collection_ids.is_empty()
                        && unique_collections.len() == collection_ids.len()
                    {
                        let endpoint = normalize_workbench_zenkb_endpoint(&cfg.base_url)?;
                        let trust_policy_ref = cfg.trust_policy_ref.unwrap_or_else(Uuid::new_v4);
                        self.upsert_workbench_trust_policy(trust_policy_ref).await?;

                        let validated = Arc::new(ValidatedZenKbConfig {
                            backend_id: workbench_id.clone(),
                            display_name: KnowledgeTitle::new("ZenKB Workbench")?,
                            endpoint: endpoint.clone(),
                            expected_instance_id,
                            allowed_addresses: cfg.allowed_addresses.clone(),
                            collection_ids,
                            credential_ref: CredentialReference::new(
                                WORKBENCH_ZENKB_CREDENTIAL_REF,
                            )?,
                            credential_env: cfg
                                .api_key_env
                                .clone()
                                .unwrap_or_else(|| "ZENKB_API_KEY".to_owned()),
                            trust_policy_ref: ExternalSourceTrustPolicyId(trust_policy_ref),
                            policy: KnowledgeBackendPolicy {
                                enabled: true,
                                required: false,
                                prompt_retrieval: KnowledgePromptRetrievalPolicy::Automatic,
                            },
                            allow_network: true,
                            allow_local_process: false,
                            allow_degraded: true,
                            allow_protected_secret: true,
                            allow_unauthenticated_workbench: cfg.auth_mode == "none",
                            max_query_bytes: 4096,
                            max_top_k: cfg.retrieval.top_k.clamp(1, 20),
                            max_result_count: cfg.retrieval.top_k.clamp(1, 20),
                            max_result_bytes: 262_144,
                            source_scope: KnowledgeBackendSourceScope::Profile,
                        });

                        let credentials: Arc<dyn CredentialPoolPort> =
                            Arc::new(WorkbenchKnowledgeCredentialPool {
                                base: self.base_credentials.clone(),
                                secret_backend: self.secret_backend.clone(),
                                auth_mode: cfg.auth_mode.clone(),
                                api_key_env: cfg.api_key_env.clone(),
                            });

                        let descriptor = KnowledgeBackendDescriptor::new(
                            workbench_id.clone(),
                            validated.display_name.clone(),
                            KnowledgeAdapterKind::new("zenkb_http")?,
                            validated.policy.clone(),
                            KnowledgeBackendLocation::Endpoint(KnowledgeUri::new(
                                endpoint.to_string(),
                            )?),
                            KnowledgeBackendSourceScope::Profile,
                            vec![validated.credential_ref.clone()],
                            Some(validated.trust_policy_ref.clone()),
                            KnowledgeBackendAccessPolicy {
                                allow_network: true,
                                allow_local_process: false,
                            },
                            KnowledgeBackendCapabilities::new(
                                true,
                                true,
                                true,
                                false,
                                true,
                                false,
                                true,
                                validated.max_query_bytes,
                                validated.max_top_k,
                                validated.max_result_count,
                                validated.max_result_bytes,
                            )?,
                        )?;

                        let retriever = ZenKbKnowledgeRetriever::new(
                            validated.clone(),
                            canonical_root.clone(),
                            credentials.clone(),
                            trust_store.clone(),
                        )?;
                        let checker = ZenKbKnowledgeBackendChecker::new(
                            validated.clone(),
                            canonical_root.clone(),
                            credentials,
                            trust_store,
                        )?;
                        authorizations.insert(workbench_id.clone(), validated);

                        registrations.push(zen_agent_adapters::KnowledgeBackendRegistration {
                            descriptor,
                            retriever: Arc::new(retriever),
                        });
                        if !allowed_backend_ids.contains(&workbench_id) {
                            allowed_backend_ids.push(workbench_id.clone());
                        }
                        sources.push(KnowledgeOperatorSourceInput {
                            backend_id: Some(workbench_id.clone()),
                            source_scope: KnowledgeBackendSourceScope::Profile,
                            source_label: "workbench/zenkb".to_owned(),
                            state: "valid".to_owned(),
                            final_source: true,
                            shadowed_sources: Vec::new(),
                            enabled: Some(true),
                            required: Some(false),
                            prompt_retrieval: Some(KnowledgePromptRetrievalPolicy::Automatic),
                            reason_code: KnowledgeReasonCode::BackendCheckReady,
                        });
                        workbench_checker = Some((workbench_id.clone(), Arc::new(checker)));
                        workbench_attached = true;
                    }
                }
            }
        }

        let registry: Arc<dyn zen_agent_ports::KnowledgeBackendRegistryPort> = Arc::new(
            StaticKnowledgeBackendRegistry::new(registrations, report.validation_errors.clone()),
        );
        let coordinator = Arc::new(zen_agent_app::KnowledgeCoordinator::new(
            registry.clone(),
            Arc::new(crate::config::ConfiguredKnowledgeHitPolicy { authorizations }),
        ));
        let checker: Arc<dyn KnowledgeBackendCheckPort> =
            Arc::new(CompositeKnowledgeBackendChecker {
                workbench: workbench_checker,
                static_checker: report.checker,
            });
        let catalog = KnowledgeOperatorCatalogInput {
            sources,
            validation_errors: report.validation_errors,
        };
        let mut deps = RuntimeKnowledgeDeps::new(registry, coordinator, allowed_backend_ids)?
            .with_operator_deps(RuntimeKnowledgeOperatorDeps {
                checker,
                check_store: Arc::new(self.store.clone()),
                catalog: Arc::new(catalog),
                workspace_id: zen_agent_app::build_bootstrap_workspace(),
                authorization_root: canonical_root,
            })?;
        if let Some(overrides) = prompt_overrides {
            deps = deps.with_prompt_retrieval_overrides(overrides);
        }
        self.knowledge_runtime.replace(deps);
        Ok(workbench_attached)
    }

    pub async fn restore_on_startup(&self) -> Result<bool> {
        if self.team_enforced {
            return Ok(false);
        }
        let _guard = self.reload_lock.lock().await;
        let saved = self.store.get_workbench_zenkb_config().await?;
        match saved {
            Some(ref cfg) => self.reload_knowledge_runtime(Some(cfg)).await,
            None => Ok(false),
        }
    }
}

#[async_trait]
impl WorkbenchZenKbControlPort for ServiceWorkbenchZenKbControl {
    async fn get_config(&self) -> Result<WorkbenchZenKbConfigSnapshot, WorkbenchZenKbControlError> {
        self.ensure_personal()?;
        let stored = self
            .store
            .get_workbench_zenkb_config()
            .await
            .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?
            .unwrap_or_else(Self::default_stored_config);
        Ok(WorkbenchZenKbConfigSnapshot {
            revision: stored.revision,
            config: Self::view_from_stored(&stored),
            hot_reloaded: None,
        })
    }

    async fn update_config(
        &self,
        request: WorkbenchZenKbConfigUpdateRequest,
    ) -> Result<WorkbenchZenKbConfigSnapshot, WorkbenchZenKbControlError> {
        self.ensure_personal()?;
        let _guard = self.reload_lock.lock().await;

        let existing = self
            .store
            .get_workbench_zenkb_config()
            .await
            .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?;

        let current_revision = existing.as_ref().map_or(0, |cfg| cfg.revision);
        if request.expected_revision != current_revision {
            return Err(WorkbenchZenKbControlError::Conflict(format!(
                "revision conflict (current revision: {current_revision})"
            )));
        }

        let prev_secret: Zeroizing<Option<String>> = Zeroizing::new(
            self.secret_backend
                .get_secret(WORKBENCH_ZENKB_SECRET_ACCOUNT)
                .await
                .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?,
        );

        let next_secret_hint = if request.clear_secret {
            None
        } else if let Some(ref secret) = request.api_key {
            Some(mask_secret_hint(secret))
        } else {
            existing.as_ref().and_then(|cfg| cfg.secret_hint.clone())
        };

        let mut expected_instance_id = match request.expected_instance_id {
            Some(raw) => Some(
                Uuid::parse_str(&raw)
                    .map_err(|error| WorkbenchZenKbControlError::InvalidInput(error.to_string()))?,
            ),
            None => existing
                .as_ref()
                .filter(|cfg| cfg.base_url == request.base_url)
                .and_then(|cfg| cfg.expected_instance_id),
        };
        let mut allowed_addresses: Vec<IpAddr> = existing
            .as_ref()
            .filter(|cfg| cfg.base_url == request.base_url)
            .map(|cfg| cfg.allowed_addresses.clone())
            .unwrap_or_default();

        // Discover instance_id and resolved addresses when enabling ZenKB.
        if request.enabled
            && !request.base_url.trim().is_empty()
            && !request.default_kb_ids.is_empty()
        {
            let token = self
                .resolve_effective_bearer_token(
                    &request.auth_mode,
                    request.api_key_env.as_deref(),
                    request.api_key.as_deref(),
                )
                .await
                .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?;
            let probe = ZenKbProbeTransport::new(
                &request.base_url,
                (!allowed_addresses.is_empty()).then_some(allowed_addresses.clone()),
                token,
                Duration::from_millis(request.retrieval.timeout_ms.clamp(100, 15_000)),
            )
            .map_err(|error| WorkbenchZenKbControlError::InvalidInput(error.to_string()))?;

            if let Ok((caps, ips)) = probe.probe_capabilities().await {
                if let Some(expected) = expected_instance_id {
                    if caps.instance_id != expected {
                        return Err(WorkbenchZenKbControlError::Conflict(
                            "ZenKB instance_id does not match the pinned expected_instance_id"
                                .to_owned(),
                        ));
                    }
                } else {
                    expected_instance_id = Some(caps.instance_id);
                }
                if !ips.is_empty() {
                    allowed_addresses = ips;
                }
            } else if allowed_addresses.is_empty() {
                if let Ok(url) = normalize_workbench_zenkb_endpoint(&request.base_url) {
                    match url.host() {
                        Some(url::Host::Ipv4(ip)) => allowed_addresses.push(IpAddr::V4(ip)),
                        Some(url::Host::Ipv6(ip)) => allowed_addresses.push(IpAddr::V6(ip)),
                        _ => {}
                    }
                }
            }
        }

        let trust_policy_ref = existing
            .as_ref()
            .and_then(|cfg| cfg.trust_policy_ref)
            .or_else(|| request.enabled.then(Uuid::new_v4));

        // Apply secret mutation before DB commit; roll back on DB failure.
        let mut secret_mutated = false;
        if request.clear_secret {
            self.secret_backend
                .delete_secret(WORKBENCH_ZENKB_SECRET_ACCOUNT)
                .await
                .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?;
            secret_mutated = true;
        } else if let Some(ref secret) = request.api_key {
            self.secret_backend
                .set_secret(WORKBENCH_ZENKB_SECRET_ACCOUNT, secret)
                .await
                .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?;
            secret_mutated = true;
        }

        let candidate = StoredWorkbenchZenKbConfig {
            revision: current_revision,
            enabled: request.enabled,
            base_url: request.base_url,
            auth_mode: request.auth_mode,
            api_key_env: request.api_key_env,
            secret_hint: next_secret_hint,
            default_kb_ids: request.default_kb_ids,
            retrieval: StoredZenKbRetrievalConfig {
                mode: request.retrieval.mode,
                top_k: request.retrieval.top_k,
                score_threshold: request.retrieval.score_threshold,
                timeout_ms: request.retrieval.timeout_ms,
                include_citations: request.retrieval.include_citations,
            },
            expected_instance_id,
            allowed_addresses,
            trust_policy_ref,
            updated_at: String::new(),
        };

        let saved = match self
            .store
            .upsert_workbench_zenkb_config_checked(request.expected_revision, candidate)
            .await
        {
            Ok(saved) => saved,
            Err(error) => {
                if secret_mutated {
                    match prev_secret.as_deref() {
                        Some(old) => {
                            let _ = self
                                .secret_backend
                                .set_secret(WORKBENCH_ZENKB_SECRET_ACCOUNT, old)
                                .await;
                        }
                        None => {
                            let _ = self
                                .secret_backend
                                .delete_secret(WORKBENCH_ZENKB_SECRET_ACCOUNT)
                                .await;
                        }
                    }
                }
                return Err(match error {
                    ProviderProfileMutationError::RevisionConflict { .. } => {
                        WorkbenchZenKbControlError::Conflict(error.to_string())
                    }
                    ProviderProfileMutationError::InvalidInput(msg) => {
                        WorkbenchZenKbControlError::InvalidInput(msg)
                    }
                    other => WorkbenchZenKbControlError::Unavailable(other.to_string()),
                });
            }
        };

        let hot_reloaded = self
            .reload_knowledge_runtime(Some(&saved))
            .await
            .unwrap_or(false);

        Ok(WorkbenchZenKbConfigSnapshot {
            revision: saved.revision,
            config: Self::view_from_stored(&saved),
            hot_reloaded: Some(hot_reloaded),
        })
    }

    async fn test_config(
        &self,
        request: WorkbenchZenKbTestRequest,
    ) -> Result<WorkbenchZenKbTestOutcome, WorkbenchZenKbControlError> {
        self.ensure_personal()?;
        let stored = self
            .store
            .get_workbench_zenkb_config()
            .await
            .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?
            .unwrap_or_else(Self::default_stored_config);

        let base_url = request.base_url.unwrap_or_else(|| stored.base_url.clone());
        if base_url.trim().is_empty() {
            return Err(WorkbenchZenKbControlError::InvalidInput(
                "ZenKB base_url is not configured".to_owned(),
            ));
        }
        let auth_mode = request
            .auth_mode
            .unwrap_or_else(|| stored.auth_mode.clone());
        let api_key_env = request.api_key_env.or_else(|| stored.api_key_env.clone());
        let timeout_ms = request
            .timeout_ms
            .unwrap_or(stored.retrieval.timeout_ms)
            .clamp(100, 60_000);
        let token = self
            .resolve_effective_bearer_token(
                &auth_mode,
                api_key_env.as_deref(),
                request.api_key.as_deref(),
            )
            .await
            .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?;

        let started = Instant::now();
        let probe =
            ZenKbProbeTransport::new(&base_url, None, token, Duration::from_millis(timeout_ms))
                .map_err(|error| WorkbenchZenKbControlError::InvalidInput(error.to_string()))?;

        match probe.list_collections().await {
            Ok((caps, collections, _ips)) => {
                let retrieval_ready = caps
                    .readiness
                    .get("retrieval")
                    .is_some_and(|state| state.ready);
                Ok(WorkbenchZenKbTestOutcome {
                    ok: true,
                    status: if retrieval_ready { "ready" } else { "degraded" }.to_owned(),
                    reason_code: if retrieval_ready {
                        "knowledge.backend_check_ready"
                    } else {
                        "knowledge.search_degraded"
                    }
                    .to_owned(),
                    message: if retrieval_ready {
                        "ZenKB connection succeeded and retrieval is ready".to_owned()
                    } else {
                        "ZenKB connected but retrieval readiness is degraded".to_owned()
                    },
                    service_version: Some(caps.service_version),
                    contract_version: Some(caps.contract_version),
                    instance_id: Some(caps.instance_id.to_string()),
                    retrieval_ready,
                    collection_count: Some(collections.len()),
                    latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                })
            }
            Err(error) => {
                let reason = error
                    .downcast_ref::<zen_agent_domain::KnowledgeBackendFailure>()
                    .map(|failure| failure.reason_code().as_str().to_owned())
                    .unwrap_or_else(|| "knowledge.backend_failed".to_owned());
                Ok(WorkbenchZenKbTestOutcome {
                    ok: false,
                    status: "failed".to_owned(),
                    reason_code: reason,
                    message: "ZenKB connectivity check failed".to_owned(),
                    service_version: None,
                    contract_version: None,
                    instance_id: None,
                    retrieval_ready: false,
                    collection_count: None,
                    latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                })
            }
        }
    }

    async fn list_collections(
        &self,
    ) -> Result<WorkbenchZenKbCollectionsOutcome, WorkbenchZenKbControlError> {
        self.ensure_personal()?;
        let stored = self
            .store
            .get_workbench_zenkb_config()
            .await
            .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?
            .ok_or_else(|| {
                WorkbenchZenKbControlError::InvalidInput("ZenKB is not configured".to_owned())
            })?;
        if stored.base_url.trim().is_empty() {
            return Err(WorkbenchZenKbControlError::InvalidInput(
                "ZenKB base_url is not configured".to_owned(),
            ));
        }
        let token = self
            .resolve_effective_bearer_token(&stored.auth_mode, stored.api_key_env.as_deref(), None)
            .await
            .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?;
        let probe = ZenKbProbeTransport::new(
            &stored.base_url,
            (!stored.allowed_addresses.is_empty()).then_some(stored.allowed_addresses.clone()),
            token,
            Duration::from_millis(stored.retrieval.timeout_ms.clamp(100, 60_000)),
        )
        .map_err(|error| WorkbenchZenKbControlError::InvalidInput(error.to_string()))?;
        let (caps, items, _ips) = probe
            .list_collections()
            .await
            .map_err(|error| WorkbenchZenKbControlError::Unavailable(error.to_string()))?;
        Ok(WorkbenchZenKbCollectionsOutcome {
            instance_id: Some(caps.instance_id.to_string()),
            collections: items
                .into_iter()
                .map(|item| WorkbenchZenKbCollectionItem {
                    id: item.id.to_string(),
                    title: item.title,
                    state: match item.state {
                        zen_agent_adapters::ZenKbCollectionState::Active => "active",
                        zen_agent_adapters::ZenKbCollectionState::Archived => "archived",
                        zen_agent_adapters::ZenKbCollectionState::Deleted => "deleted",
                    }
                    .to_owned(),
                    updated_at: item.updated_at,
                })
                .collect(),
        })
    }
}

pub(crate) async fn restore_workbench_zenkb_on_startup(
    profile_dir: &Path,
    workspace_root: &Path,
    store: &SqliteRuntimeStateStore,
    secret_backend: Arc<dyn DynProtectedSecretBackend>,
    base_credentials: Arc<dyn CredentialPoolPort>,
    knowledge_runtime: Arc<ReloadableKnowledgeRuntime>,
) -> Result<bool> {
    let control = ServiceWorkbenchZenKbControl::new(
        false,
        profile_dir.to_path_buf(),
        workspace_root.to_path_buf(),
        store.clone(),
        secret_backend,
        base_credentials,
        knowledge_runtime,
    );
    control.restore_on_startup().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::State as AxumState,
        http::{HeaderMap, StatusCode},
        routing::{get, post},
        Json, Router,
    };
    use serde_json::{json, Value};
    use tokio::net::TcpListener;
    use zen_agent_adapters::{
        EmptyKnowledgeBackendRegistry, InMemoryProtectedSecretBackend, LocalCredentialPool,
        StubChatModel,
    };
    use zen_agent_app::{KnowledgeOperatorSearchRequest, RuntimeBuilder};
    use zen_agent_domain::{ApprovalTtlPolicy, KnowledgeMetadata};

    #[derive(Clone)]
    struct MockZenKbServer {
        instance_id: Uuid,
        collection_id: Uuid,
        document_id: Uuid,
        revision_id: Uuid,
        chunk_id: Uuid,
        expected_token: String,
    }

    fn require_bearer(headers: &HeaderMap, expected: &str) -> Result<(), StatusCode> {
        let auth = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or(StatusCode::UNAUTHORIZED)?;
        if auth == format!("Bearer {expected}") {
            Ok(())
        } else {
            Err(StatusCode::UNAUTHORIZED)
        }
    }

    async fn mock_capabilities(
        AxumState(srv): AxumState<MockZenKbServer>,
        headers: HeaderMap,
    ) -> Result<Json<Value>, StatusCode> {
        require_bearer(&headers, &srv.expected_token)?;
        Ok(Json(json!({
            "request_id": "req-cap-1",
            "service_name": "ZenKB",
            "service_version": "1.2.3",
            "contract_version": "3.0",
            "instance_id": srv.instance_id,
            "features": {
                "search": { "implemented": true, "ready": true, "reason": null },
                "citations": { "implemented": true, "ready": true, "reason": null },
                "collections": { "implemented": true, "ready": true, "reason": null },
                "client_authentication": { "implemented": true, "ready": true, "reason": null }
            },
            "limits": {
                "query_bytes": 4096,
                "max_top_k": 20,
                "search_text_bytes": 65536,
                "search_response_bytes": 262144,
                "max_fetch_bytes": 65536,
                "max_deadline_ms": 30000
            },
            "index_generation": Uuid::new_v4(),
            "embedding_profile_id": Uuid::new_v4(),
            "readiness": {
                "retrieval": { "implemented": true, "ready": true, "reason": null }
            }
        })))
    }

    async fn mock_collections(
        AxumState(srv): AxumState<MockZenKbServer>,
        headers: HeaderMap,
    ) -> Result<Json<Value>, StatusCode> {
        require_bearer(&headers, &srv.expected_token)?;
        Ok(Json(json!({
            "request_id": "req-col-1",
            "items": [{
                "request_id": "req-col-1",
                "id": srv.collection_id,
                "title": "Engineering Docs",
                "state": "active",
                "created_at": "2026-12-01T00:00:00Z",
                "updated_at": "2026-12-31T00:00:00Z"
            }],
            "next_cursor": null
        })))
    }

    async fn mock_search(
        AxumState(srv): AxumState<MockZenKbServer>,
        headers: HeaderMap,
    ) -> Result<Json<Value>, StatusCode> {
        use sha2::{Digest, Sha256};
        require_bearer(&headers, &srv.expected_token)?;
        let excerpt = "Hot-reloaded ZenKB answer";
        let version_uri = format!(
            "zenkb://{}/documents/{}/revisions/{}#chunk={}",
            srv.instance_id, srv.document_id, srv.revision_id, srv.chunk_id
        );
        let text_hash = format!("{:x}", Sha256::digest(excerpt.as_bytes()));
        let locator = json!({
            "start_char": 0,
            "end_char": excerpt.len(),
            "start_line": 1,
            "end_line": 1,
            "page_start": null,
            "page_end": null,
            "generated_description": false
        });
        Ok(Json(json!({
            "request_id": "req-search-1",
            "index_generation": Uuid::new_v4(),
            "status": "ok",
            "duration_ms": 4.2,
            "warnings": [],
            "truncated": false,
            "ranking_method": "rrf",
            "reranker": null,
            "hits": [{
                "collection_id": srv.collection_id,
                "document_id": srv.document_id,
                "revision_id": srv.revision_id,
                "chunk_set_id": Uuid::new_v4(),
                "chunk_id": srv.chunk_id,
                "title": "Runbook",
                "text": excerpt,
                "text_hash": text_hash,
                "locator": locator,
                "citation": {
                    "reference": "ref-1",
                    "key_id": "k1",
                    "schema_version": 1,
                    "instance_id": srv.instance_id,
                    "collection_id": srv.collection_id,
                    "document_id": srv.document_id,
                    "revision_id": srv.revision_id,
                    "chunk_id": srv.chunk_id,
                    "text_hash": text_hash,
                    "locator": locator,
                    "version_uri": version_uri
                },
                "rank": 1,
                "ranking_method": "rrf",
                "rerank_score": null,
                "reranker": null,
                "semantic_score": null,
                "lexical_score": null,
                "fusion_score": 0.9,
                "truncated": false
            }]
        })))
    }

    #[tokio::test]
    async fn zenkb_workbench_test_save_collections_hot_reload_and_detach() -> Result<()> {
        let secret = "zkb-e2e-secret-token-4321".to_owned();
        let mock = MockZenKbServer {
            instance_id: Uuid::new_v4(),
            collection_id: Uuid::new_v4(),
            document_id: Uuid::new_v4(),
            revision_id: Uuid::new_v4(),
            chunk_id: Uuid::new_v4(),
            expected_token: secret.clone(),
        };
        let app_mock = Router::new()
            .route("/api/v1/capabilities", get(mock_capabilities))
            .route("/api/v1/collections", get(mock_collections))
            .route("/api/v1/search", post(mock_search))
            .with_state(mock.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app_mock).await;
        });

        let dir = tempfile::tempdir()?;
        let profile_dir = dir.path().join("profile");
        let workspace_dir = dir.path().join("workspace");
        std::fs::create_dir_all(&profile_dir)?;
        std::fs::create_dir_all(&workspace_dir)?;
        let db_path = profile_dir.join("runtime.sqlite3");
        let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?;
        let secret_backend = Arc::new(InMemoryProtectedSecretBackend::default());
        let base_creds: Arc<dyn CredentialPoolPort> = Arc::new(LocalCredentialPool::empty());

        let initial_registry: Arc<dyn zen_agent_ports::KnowledgeBackendRegistryPort> =
            Arc::new(EmptyKnowledgeBackendRegistry);
        let initial_coord = Arc::new(zen_agent_app::KnowledgeCoordinator::new(
            initial_registry.clone(),
            Arc::new(crate::config::ConfiguredKnowledgeHitPolicy {
                authorizations: Default::default(),
            }),
        ));
        let knowledge_runtime = Arc::new(ReloadableKnowledgeRuntime::new(
            RuntimeKnowledgeDeps::new(initial_registry, initial_coord, [])?,
        ));
        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(&db_url)
            .with_sqlite_runtime_state_store(store.clone())
            .with_workspace_root(workspace_dir.clone())
            .with_reloadable_knowledge_runtime(knowledge_runtime.clone())
            .build_with_chat_model(StubChatModel)
            .await?;

        let control = ServiceWorkbenchZenKbControl::new(
            false,
            profile_dir,
            workspace_dir,
            store.clone(),
            secret_backend.clone(),
            base_creds,
            knowledge_runtime.clone(),
        );

        let initial = control.get_config().await.expect("get default");
        assert_eq!(initial.revision, 0);
        assert!(!initial.config.enabled);

        let base_url = format!("http://{addr}");
        let probed = control
            .test_config(WorkbenchZenKbTestRequest {
                base_url: Some(base_url.clone()),
                auth_mode: Some("bearer_secret".to_owned()),
                api_key_env: None,
                api_key: Some(secret.clone()),
                timeout_ms: Some(5000),
            })
            .await
            .expect("test draft");
        assert!(probed.ok, "{probed:?}");
        assert_eq!(probed.service_version.as_deref(), Some("1.2.3"));
        assert_eq!(probed.contract_version.as_deref(), Some("3.0"));
        assert_eq!(
            probed.instance_id.as_deref(),
            Some(mock.instance_id.to_string()).as_deref()
        );
        assert!(probed.retrieval_ready);
        assert_eq!(probed.collection_count, Some(1));

        let saved = control
            .update_config(WorkbenchZenKbConfigUpdateRequest {
                expected_revision: 0,
                enabled: true,
                base_url: base_url.clone(),
                auth_mode: "bearer_secret".to_owned(),
                api_key_env: None,
                api_key: Some(secret.clone()),
                clear_secret: false,
                default_kb_ids: vec![mock.collection_id.to_string()],
                retrieval: WorkbenchZenKbRetrievalConfig::default(),
                expected_instance_id: None,
            })
            .await
            .expect("save config");
        assert_eq!(saved.revision, 1);
        assert_eq!(saved.hot_reloaded, Some(true));
        assert!(saved.config.has_secret);
        assert!(!serde_json::to_string(&saved)?.contains(&secret));

        // Verify stale revision rejected.
        let conflict = control
            .update_config(WorkbenchZenKbConfigUpdateRequest {
                expected_revision: 0,
                enabled: false,
                base_url: String::new(),
                auth_mode: "bearer_env".to_owned(),
                api_key_env: None,
                api_key: None,
                clear_secret: false,
                default_kb_ids: Vec::new(),
                retrieval: WorkbenchZenKbRetrievalConfig::default(),
                expected_instance_id: None,
            })
            .await
            .expect_err("stale revision must conflict");
        assert!(matches!(conflict, WorkbenchZenKbControlError::Conflict(_)));

        // Collections endpoint uses stored secret.
        let collections = control.list_collections().await.expect("list collections");
        assert_eq!(collections.collections.len(), 1);
        assert_eq!(
            collections.collections[0].id,
            mock.collection_id.to_string()
        );

        // Live knowledge search immediately queries the mock ZenKB server.
        let search = app
            .search_knowledge_for_operator(KnowledgeOperatorSearchRequest {
                query_text: "runbook".to_owned(),
                backend_ids: vec![KnowledgeBackendId::new(WORKBENCH_ZENKB_BACKEND_ID)?],
                source_ids: Vec::new(),
                metadata_filter: KnowledgeMetadata::empty(),
                top_k: 5,
                token_budget: 1024,
                deadline: time::OffsetDateTime::now_utc() + time::Duration::seconds(5),
            })
            .await
            .expect("live knowledge search");
        assert_eq!(search.hits.len(), 1);
        assert!(search.hits[0]
            .excerpt
            .as_str()
            .contains("Hot-reloaded ZenKB answer"));

        // Disabling detaches zenkb-workbench immediately.
        let disabled = control
            .update_config(WorkbenchZenKbConfigUpdateRequest {
                expected_revision: 1,
                enabled: false,
                base_url,
                auth_mode: "bearer_secret".to_owned(),
                api_key_env: None,
                api_key: None,
                clear_secret: false,
                default_kb_ids: vec![mock.collection_id.to_string()],
                retrieval: WorkbenchZenKbRetrievalConfig::default(),
                expected_instance_id: None,
            })
            .await
            .expect("disable");
        assert_eq!(disabled.revision, 2);
        assert_eq!(disabled.hot_reloaded, Some(false));
        assert!(app
            .list_knowledge_backends_for_operator()
            .await?
            .backends
            .is_empty());

        server_task.abort();
        Ok(())
    }
}
