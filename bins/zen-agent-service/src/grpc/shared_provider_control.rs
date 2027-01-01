use super::*;

#[derive(Debug)]
pub(crate) enum ProviderControlError {
    InvalidInput(String),
    NotFound(String),
    #[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
    Conflict(String),
    Build(anyhow::Error),
    Internal(anyhow::Error),
}

impl ProviderControlError {
    pub(crate) fn into_tonic_status(self) -> tonic::Status {
        match self {
            Self::InvalidInput(message) => tonic::Status::invalid_argument(message),
            Self::NotFound(message) => tonic::Status::not_found(message),
            Self::Conflict(message) => tonic::Status::aborted(message),
            Self::Build(error) | Self::Internal(error) => internal_error(error),
        }
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderStatusView {
    pub provider: String,
    pub active_model: String,
    pub active_profile_name: Option<String>,
    pub base_url: Option<String>,
    pub runtime_implementation: String,
    pub configured_model_count: usize,
    pub latest_check_status: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct SharedProviderModelsView {
    pub active_model: String,
    pub models: Vec<ResolvedModelEntry>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderModelSwitchOutcome {
    pub previous_model: String,
    pub status: SharedProviderStatusView,
    pub status_snapshot: ProviderStatusSnapshot,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfileView {
    pub profile_name: String,
    pub provider: String,
    pub active_model: String,
    pub base_url: Option<String>,
    pub model_count: usize,
    pub latest_check_status: Option<String>,
    pub revision: u64,
    pub api_format: String,
    pub default_model: String,
    pub api_key_env: Option<String>,
    pub secret_hint: Option<String>,
    pub api_version: Option<String>,
    pub models: Vec<ProviderModelDescriptor>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfileUpsertInput {
    pub expected_revision: Option<u64>,
    pub provider: String,
    pub api_format: Option<String>,
    pub base_url: Option<String>,
    pub api_version: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub clear_secret: bool,
    pub default_model: String,
    pub active_model: Option<String>,
    pub models: Vec<ProviderModelDescriptor>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfileUpsertOutcome {
    pub profile: SharedProviderProfileView,
    pub status: SharedProviderStatusView,
    pub hot_reloaded: bool,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfileDeleteOutcome {
    pub deleted_profile_name: String,
    pub active_profile_name: Option<String>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfileTestOutcome {
    pub ok: bool,
    pub status: String,
    pub reason_code: String,
    pub message: String,
    pub checked_at: String,
    pub latency_ms: u64,
    pub latest_check_status: String,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfilesView {
    pub active_profile_name: Option<String>,
    pub profiles: Vec<SharedProviderProfileView>,
    pub snapshots: Vec<ProtoProviderProfileSnapshot>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfileSwitchOutcome {
    pub previous_profile_name: Option<String>,
    pub status: SharedProviderStatusView,
    pub profile_snapshot: ProtoProviderProfileSnapshot,
}

#[derive(Clone)]
pub(crate) struct SharedProviderControl {
    switch_lock: Arc<tokio::sync::RwLock<()>>,
    provider_state: SwitchableChatModel,
    provider_profiles: SqliteRuntimeStateStore,
    secret_backend: Option<Arc<dyn crate::secret_backend::DynProtectedSecretBackend>>,
    credential_env_keys: Arc<BTreeMap<String, String>>,
    team_enforced: bool,
}

#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
impl SharedProviderControl {
    pub(crate) fn new(
        switch_lock: Arc<tokio::sync::RwLock<()>>,
        provider_state: SwitchableChatModel,
        provider_profiles: SqliteRuntimeStateStore,
        team_enforced: bool,
    ) -> Self {
        Self {
            switch_lock,
            provider_state,
            provider_profiles,
            secret_backend: None,
            credential_env_keys: Arc::new(BTreeMap::new()),
            team_enforced,
        }
    }

    pub(crate) fn with_secret_backend(
        mut self,
        secret_backend: Arc<dyn crate::secret_backend::DynProtectedSecretBackend>,
    ) -> Self {
        self.secret_backend = Some(secret_backend);
        self
    }

    pub(crate) fn with_credential_env_keys(
        mut self,
        credential_env_keys: Arc<BTreeMap<String, String>>,
    ) -> Self {
        self.credential_env_keys = credential_env_keys;
        self
    }

    #[cfg(feature = "edition-personal")]
    async fn resolve_profile_secret(
        &self,
        profile_name: &str,
        has_secret_hint: bool,
    ) -> Result<Option<zeroize::Zeroizing<String>>, ProviderControlError> {
        if !has_secret_hint {
            return Ok(None);
        }
        let Some(backend) = self.secret_backend.as_ref() else {
            return Ok(None);
        };
        let account = crate::workbench_zenkb::provider_secret_account(profile_name);
        backend
            .get_secret(&account)
            .await
            .map(|opt| {
                opt.map(|s| zeroize::Zeroizing::new(s.trim().to_owned()))
                    .filter(|s| !s.is_empty())
            })
            .map_err(ProviderControlError::Internal)
    }

    #[cfg(not(feature = "edition-personal"))]
    async fn resolve_profile_secret(
        &self,
        _profile_name: &str,
        _has_secret_hint: bool,
    ) -> Result<Option<zeroize::Zeroizing<String>>, ProviderControlError> {
        Ok(None)
    }

    pub(crate) fn team_enforced(&self) -> bool {
        self.team_enforced
    }

    fn memory_status(&self) -> Result<ResolvedProviderStatus, ProviderControlError> {
        self.provider_state
            .status
            .read()
            .map(|status| status.clone())
            .map_err(|_| {
                ProviderControlError::Internal(anyhow::anyhow!("provider status lock poisoned"))
            })
    }

    fn runtime_implementation(&self) -> Result<String, ProviderControlError> {
        self.provider_state
            .inner
            .read()
            .map(|model| model.implementation_label().to_owned())
            .map_err(|_| {
                ProviderControlError::Internal(anyhow::anyhow!(
                    "provider implementation lock poisoned"
                ))
            })
    }

    async fn active_status_and_profile(
        &self,
    ) -> Result<(Option<ProviderProfile>, ResolvedProviderStatus), ProviderControlError> {
        let profile = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(ProviderControlError::Internal)?;
        let status = match &profile {
            Some(profile) => resolved_status_from_provider_profile(profile),
            None => self.memory_status()?,
        };
        Ok((profile, status))
    }

    fn status_view(
        &self,
        status: &ResolvedProviderStatus,
        runtime_implementation: String,
        active_profile_name: Option<String>,
        latest_check_status: Option<String>,
    ) -> SharedProviderStatusView {
        SharedProviderStatusView {
            provider: status.provider.clone(),
            active_model: status.active_model.clone(),
            active_profile_name,
            base_url: status.base_url.clone(),
            runtime_implementation,
            configured_model_count: status.models.len(),
            latest_check_status,
        }
    }

    pub(crate) async fn status_snapshot(
        &self,
    ) -> Result<ProviderStatusSnapshot, ProviderControlError> {
        let _guard = self.switch_lock.read().await;
        let (profile, mut status) = self.active_status_and_profile().await?;
        apply_service_reliability_timeouts(&mut status, &self.provider_state.reliability);
        let runtime_implementation = self.runtime_implementation()?;
        let latest_check = match &profile {
            Some(profile) => self
                .provider_profiles
                .latest_provider_check_evidence(profile.profile_name.as_str())
                .await
                .map_err(ProviderControlError::Internal)?,
            None => None,
        };
        Ok(map_provider_status_snapshot(
            status,
            runtime_implementation,
            latest_check.as_ref(),
        ))
    }

    pub(crate) async fn provider_status_view(
        &self,
    ) -> Result<SharedProviderStatusView, ProviderControlError> {
        let _guard = self.switch_lock.read().await;
        let (profile, mut status) = self.active_status_and_profile().await?;
        apply_service_reliability_timeouts(&mut status, &self.provider_state.reliability);
        let runtime_implementation = self.runtime_implementation()?;
        let latest_check_status = match &profile {
            Some(profile) => self
                .provider_profiles
                .latest_provider_check_evidence(profile.profile_name.as_str())
                .await
                .map_err(ProviderControlError::Internal)?
                .map(|check| check.status.as_str().to_owned()),
            None => None,
        };
        Ok(self.status_view(
            &status,
            runtime_implementation,
            profile.map(|profile| profile.profile_name.as_str().to_owned()),
            latest_check_status,
        ))
    }

    pub(crate) async fn list_models(
        &self,
    ) -> Result<SharedProviderModelsView, ProviderControlError> {
        let _guard = self.switch_lock.read().await;
        let (_, status) = self.active_status_and_profile().await?;
        Ok(SharedProviderModelsView {
            active_model: status.active_model,
            models: status.models,
        })
    }

    fn install_model(
        &self,
        next_model: ConfiguredChatModel,
        next_status: ResolvedProviderStatus,
    ) -> Result<(), ProviderControlError> {
        // Acquire both locks in the same order as the dispatch snapshot.
        let mut model = self.provider_state.inner.write().map_err(|_| {
            ProviderControlError::Internal(anyhow::anyhow!("chat model lock poisoned"))
        })?;
        let mut status = self.provider_state.status.write().map_err(|_| {
            ProviderControlError::Internal(anyhow::anyhow!("provider status lock poisoned"))
        })?;
        *model = next_model;
        *status = next_status;
        Ok(())
    }

    pub(crate) async fn switch_model(
        &self,
        requested_model: &str,
    ) -> Result<SharedProviderModelSwitchOutcome, ProviderControlError> {
        let _guard = self.switch_lock.write().await;
        let (current_profile, current_status) = self.active_status_and_profile().await?;
        let selected = current_status
            .models
            .iter()
            .find(|entry| entry.model == requested_model)
            .cloned()
            .ok_or_else(|| {
                tracing::warn!(
                    provider = %current_status.provider,
                    requested_model = %requested_model,
                    reason_code = "provider.model_not_configured",
                    "rejected provider model switch"
                );
                ProviderControlError::InvalidInput("requested model is not configured".to_owned())
            })?;
        let previous_model = current_status.active_model.clone();
        let mut next_status = if let Some(profile) = &current_profile {
            let mut next_profile = profile.clone();
            next_profile.active_model = selected.model.clone();
            next_profile.updated_at = OffsetDateTime::now_utc();
            next_profile
                .validate()
                .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
            resolved_status_from_provider_profile(&next_profile)
        } else {
            resolve_switched_provider_status(&current_status, &selected)
        };
        apply_service_reliability_timeouts(&mut next_status, &self.provider_state.reliability);
        let profile_secret = match &current_profile {
            Some(profile) => {
                let has_hint = self
                    .provider_profiles
                    .get_provider_profile_with_meta(&profile.profile_name)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|meta| meta.secret_hint.is_some());
                self.resolve_profile_secret(profile.profile_name.as_str(), has_hint)
                    .await?
            }
            None => None,
        };
        let next_model =
            build_chat_model_from_provider_status_with_secret(&next_status, profile_secret)
                .map_err(|error| {
                    tracing::warn!(
                        provider = %next_status.provider,
                        previous_model = %previous_model,
                        requested_model = %requested_model,
                        reason_code = "provider.model_build_failed",
                        "provider model switch failed before persisting"
                    );
                    ProviderControlError::Build(error)
                })?;
        let runtime_implementation = next_model.implementation_label().to_owned();
        if let Some(profile) = &current_profile {
            self.provider_profiles
                .switch_active_model(SwitchActiveModelRequest {
                    profile_name: profile.profile_name.clone(),
                    model: requested_model.to_owned(),
                })
                .await
                .map_err(|error| {
                    tracing::warn!(
                        provider = %next_status.provider,
                        profile_name = %profile.profile_name.as_str(),
                        previous_model = %previous_model,
                        requested_model = %requested_model,
                        reason_code = "provider.model_persist_failed",
                        "failed to persist provider model switch"
                    );
                    ProviderControlError::Internal(error)
                })?
                .ok_or_else(|| {
                    ProviderControlError::NotFound("active provider profile not found".to_owned())
                })?;
        }
        self.install_model(next_model, next_status.clone())?;
        let active_profile_name = current_profile
            .as_ref()
            .map(|profile| profile.profile_name.as_str().to_owned());
        tracing::info!(
            provider = %next_status.provider,
            profile_name = active_profile_name.as_deref().unwrap_or(""),
            previous_model = %previous_model,
            active_model = %next_status.active_model,
            runtime_implementation = %runtime_implementation,
            "switched active provider model"
        );
        let latest_check_status = match &active_profile_name {
            Some(profile_name) => self
                .provider_profiles
                .latest_provider_check_evidence(profile_name)
                .await
                .ok()
                .flatten()
                .map(|check| check.status.as_str().to_owned()),
            None => None,
        };
        let status = self.status_view(
            &next_status,
            runtime_implementation.clone(),
            active_profile_name,
            latest_check_status,
        );
        let status_snapshot =
            map_provider_status_snapshot(next_status, runtime_implementation, None);
        Ok(SharedProviderModelSwitchOutcome {
            previous_model,
            status,
            status_snapshot,
        })
    }

    pub(crate) async fn list_provider_profiles(
        &self,
    ) -> Result<SharedProviderProfilesView, ProviderControlError> {
        let _guard = self.switch_lock.read().await;
        let profiles_meta = self
            .provider_profiles
            .list_provider_profiles_with_meta()
            .await
            .map_err(ProviderControlError::Internal)?;
        let active_profile_name = profiles_meta
            .iter()
            .find(|meta| meta.is_active)
            .map(|meta| meta.profile.profile_name.as_str().to_owned());
        let profile_names: Vec<String> = profiles_meta
            .iter()
            .map(|meta| meta.profile.profile_name.as_str().to_owned())
            .collect();
        let latest_checks = self
            .provider_profiles
            .latest_provider_check_evidence_batch(&profile_names)
            .await
            .map_err(ProviderControlError::Internal)?;
        let mut views = Vec::with_capacity(profiles_meta.len());
        let mut snapshots = Vec::with_capacity(profiles_meta.len());
        for meta in &profiles_meta {
            let profile = &meta.profile;
            let latest_check = latest_checks.get(profile.profile_name.as_str());
            views.push(SharedProviderProfileView {
                profile_name: profile.profile_name.as_str().to_owned(),
                provider: profile.provider.clone(),
                active_model: profile.active_model.clone(),
                base_url: profile.base_url.clone(),
                model_count: profile.allowed_models.len(),
                latest_check_status: latest_check.map(|check| check.status.as_str().to_owned()),
                revision: meta.revision,
                api_format: profile.api_format.as_str().to_owned(),
                default_model: profile.default_model.clone(),
                api_key_env: profile
                    .credential_ref
                    .as_ref()
                    .map(|r| r.as_str().to_owned()),
                secret_hint: meta.secret_hint.clone(),
                api_version: profile.api_version.clone(),
                models: profile.allowed_models.clone(),
            });
            let latest_snapshot = latest_check
                .map(|evidence| zen_agent_app::snapshot_from_evidence(evidence.clone()))
                .map(map_provider_check_evidence_snapshot);
            snapshots.push(map_provider_profile_snapshot(profile, latest_snapshot));
        }
        Ok(SharedProviderProfilesView {
            active_profile_name,
            profiles: views,
            snapshots,
        })
    }

    pub(crate) async fn create_provider_profile(
        &self,
        profile_json: &str,
    ) -> Result<ProtoProviderProfileSnapshot, ProviderControlError> {
        let _guard = self.switch_lock.write().await;
        let profile = provider_profile_from_json(profile_json)
            .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
        let profile = self
            .provider_profiles
            .upsert_provider_profile(profile)
            .await
            .map_err(ProviderControlError::Internal)?;
        let latest_check = self
            .provider_profiles
            .latest_provider_check_evidence(profile.profile_name.as_str())
            .await
            .map_err(ProviderControlError::Internal)?;
        let latest_snapshot = latest_check
            .as_ref()
            .map(|evidence| zen_agent_app::snapshot_from_evidence(evidence.clone()))
            .map(map_provider_check_evidence_snapshot);
        Ok(map_provider_profile_snapshot(&profile, latest_snapshot))
    }

    pub(crate) async fn switch_provider_profile(
        &self,
        profile_name: &str,
    ) -> Result<SharedProviderProfileSwitchOutcome, ProviderControlError> {
        let _guard = self.switch_lock.write().await;
        let parsed = ProviderProfileName::new(profile_name.to_owned())
            .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
        let previous_profile_name = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(ProviderControlError::Internal)?
            .map(|profile| profile.profile_name.as_str().to_owned());
        let target = self
            .provider_profiles
            .get_provider_profile_by_name(&parsed)
            .await
            .map_err(ProviderControlError::Internal)?
            .ok_or_else(|| {
                tracing::warn!(
                    profile_name = %parsed.as_str(),
                    reason_code = "provider.profile_not_found",
                    "rejected provider profile switch"
                );
                ProviderControlError::NotFound("provider profile not found".to_owned())
            })?;
        let mut next_status = resolved_status_from_provider_profile(&target);
        apply_service_reliability_timeouts(&mut next_status, &self.provider_state.reliability);
        let has_hint = self
            .provider_profiles
            .get_provider_profile_with_meta(&target.profile_name)
            .await
            .ok()
            .flatten()
            .is_some_and(|meta| meta.secret_hint.is_some());
        let profile_secret = self
            .resolve_profile_secret(target.profile_name.as_str(), has_hint)
            .await?;
        let next_model =
            build_chat_model_from_provider_status_with_secret(&next_status, profile_secret)
                .map_err(|error| {
                    tracing::warn!(
                        provider = %next_status.provider,
                        profile_name = %parsed.as_str(),
                        reason_code = "provider.profile_build_failed",
                        "provider profile switch failed before persisting"
                    );
                    ProviderControlError::Build(error)
                })?;
        let runtime_implementation = next_model.implementation_label().to_owned();
        let switched = self
            .provider_profiles
            .switch_active_provider_profile(SwitchActiveProfileRequest {
                profile_name: parsed.clone(),
            })
            .await
            .map_err(|error| {
                tracing::warn!(
                    provider = %next_status.provider,
                    profile_name = %parsed.as_str(),
                    reason_code = "provider.profile_persist_failed",
                    "failed to persist provider profile switch"
                );
                ProviderControlError::Internal(error)
            })?
            .ok_or_else(|| {
                ProviderControlError::NotFound("provider profile not found".to_owned())
            })?;
        self.install_model(next_model, next_status.clone())?;
        tracing::info!(
            provider = %next_status.provider,
            previous_profile_name = previous_profile_name.as_deref().unwrap_or(""),
            profile_name = %switched.profile_name.as_str(),
            active_model = %next_status.active_model,
            runtime_implementation = %runtime_implementation,
            "switched active provider profile"
        );
        let latest_check = self
            .provider_profiles
            .latest_provider_check_evidence(switched.profile_name.as_str())
            .await
            .ok()
            .flatten();
        let status = self.status_view(
            &next_status,
            runtime_implementation.clone(),
            Some(switched.profile_name.as_str().to_owned()),
            latest_check
                .as_ref()
                .map(|check| check.status.as_str().to_owned()),
        );
        let latest_snapshot = latest_check
            .as_ref()
            .map(|evidence| zen_agent_app::snapshot_from_evidence(evidence.clone()))
            .map(map_provider_check_evidence_snapshot);
        let profile_snapshot = map_provider_profile_snapshot(&switched, latest_snapshot);
        Ok(SharedProviderProfileSwitchOutcome {
            previous_profile_name,
            status,
            profile_snapshot,
        })
    }

    #[cfg(feature = "edition-personal")]
    pub(crate) async fn upsert_provider_profile_workbench(
        &self,
        profile_name: &str,
        input: SharedProviderProfileUpsertInput,
    ) -> Result<SharedProviderProfileUpsertOutcome, ProviderControlError> {
        let _guard = self.switch_lock.write().await;
        let parsed_name = ProviderProfileName::new(profile_name.to_owned())
            .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
        let existing_meta = self
            .provider_profiles
            .get_provider_profile_with_meta(&parsed_name)
            .await
            .map_err(ProviderControlError::Internal)?;

        let api_format = match input.api_format.as_deref() {
            Some(raw) => parse_provider_api_format(raw)
                .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?,
            None => match input.provider.as_str() {
                "stub" => ProviderApiFormat::Stub,
                "anthropic" => ProviderApiFormat::AnthropicCompatible,
                _ => ProviderApiFormat::OpenAiCompatible,
            },
        };
        let active_model = input
            .active_model
            .unwrap_or_else(|| input.default_model.clone());
        let credential_ref = input
            .api_key_env
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(CredentialReference::new)
            .transpose()
            .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
        let auth_source = if credential_ref.is_some() {
            ProviderAuthSource::CredentialRef
        } else {
            ProviderAuthSource::None
        };
        let max_context_units = input
            .models
            .iter()
            .find(|m| m.model == active_model)
            .and_then(|m| m.max_context_units)
            .or_else(|| existing_meta.as_ref().map(|m| m.profile.max_context_units))
            .unwrap_or(128_000)
            .max(2);
        let auto_compact_threshold = existing_meta
            .as_ref()
            .map(|m| m.profile.auto_compact_threshold)
            .filter(|t| *t > 0 && *t < max_context_units)
            .unwrap_or_else(|| (max_context_units.saturating_mul(3) / 4).max(1));

        let api_version = match input.api_version {
            Some(v) if !v.trim().is_empty() => Some(v),
            _ if api_format == ProviderApiFormat::AnthropicCompatible => {
                Some("2023-06-01".to_owned())
            }
            _ => None,
        };

        let profile = ProviderProfile::new(
            existing_meta
                .as_ref()
                .map(|m| m.profile.profile_id.clone())
                .unwrap_or_else(|| ProviderProfileId(uuid::Uuid::new_v4())),
            parsed_name.clone(),
            input.provider,
            api_format,
            auth_source,
            credential_ref,
            input.base_url,
            api_version,
            input.default_model,
            active_model,
            input.models,
            "supported".to_owned(),
            None,
            "supported".to_owned(),
            None,
            max_context_units,
            auto_compact_threshold,
            ProviderProfileReadinessState::Ready,
            existing_meta
                .as_ref()
                .and_then(|m| m.profile.trust_policy_ref.clone()),
        )
        .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;

        // Check revision early before touching the secret backend.
        if let Some(ref existing) = existing_meta {
            if input.expected_revision != Some(existing.revision) {
                return Err(ProviderControlError::Conflict(format!(
                    "revision conflict (current revision: {})",
                    existing.revision
                )));
            }
        } else if input.expected_revision.is_some_and(|rev| rev != 0) {
            return Err(ProviderControlError::Conflict(
                "revision conflict (current revision: 0)".to_owned(),
            ));
        }

        let secret_account = crate::workbench_zenkb::provider_secret_account(parsed_name.as_str());
        let mutating_secret = input.clear_secret || input.api_key.is_some();
        let prev_secret: zeroize::Zeroizing<Option<String>> = if mutating_secret {
            if let Some(backend) = self.secret_backend.as_ref() {
                zeroize::Zeroizing::new(
                    backend
                        .get_secret(&secret_account)
                        .await
                        .map_err(ProviderControlError::Internal)?,
                )
            } else {
                zeroize::Zeroizing::new(None)
            }
        } else {
            zeroize::Zeroizing::new(None)
        };

        let secret_hint_update = if input.clear_secret {
            if let Some(backend) = self.secret_backend.as_ref() {
                backend
                    .delete_secret(&secret_account)
                    .await
                    .map_err(ProviderControlError::Internal)?;
            }
            Some(None)
        } else if let Some(ref secret) = input.api_key {
            let backend = self.secret_backend.as_ref().ok_or_else(|| {
                ProviderControlError::Internal(anyhow::anyhow!("secret backend unavailable"))
            })?;
            backend
                .set_secret(&secret_account, secret)
                .await
                .map_err(ProviderControlError::Internal)?;
            Some(Some(crate::workbench_zenkb::mask_secret_hint(secret)))
        } else {
            None
        };

        let saved_meta = match self
            .provider_profiles
            .upsert_provider_profile_checked(
                profile,
                input.expected_revision,
                secret_hint_update.clone(),
            )
            .await
        {
            Ok(meta) => meta,
            Err(error) => {
                if secret_hint_update.is_some() {
                    if let Some(backend) = self.secret_backend.as_ref() {
                        match prev_secret.as_deref() {
                            Some(old) => {
                                let _ = backend.set_secret(&secret_account, old).await;
                            }
                            None => {
                                let _ = backend.delete_secret(&secret_account).await;
                            }
                        }
                    }
                }
                return Err(match error {
                    zen_agent_adapters::ProviderProfileMutationError::RevisionConflict {
                        ..
                    } => ProviderControlError::Conflict(error.to_string()),
                    zen_agent_adapters::ProviderProfileMutationError::InvalidInput(msg) => {
                        ProviderControlError::InvalidInput(msg)
                    }
                    other => ProviderControlError::Internal(other.into()),
                });
            }
        };

        let mut hot_reloaded = false;
        if saved_meta.is_active {
            let mut next_status = resolved_status_from_provider_profile(&saved_meta.profile);
            apply_service_reliability_timeouts(&mut next_status, &self.provider_state.reliability);
            let effective_secret = self
                .resolve_profile_secret(
                    saved_meta.profile.profile_name.as_str(),
                    saved_meta.secret_hint.is_some(),
                )
                .await?;
            if let Ok(next_model) =
                build_chat_model_from_provider_status_with_secret(&next_status, effective_secret)
            {
                self.install_model(next_model, next_status)?;
                hot_reloaded = true;
            }
        }

        let latest_check = self
            .provider_profiles
            .latest_provider_check_evidence(saved_meta.profile.profile_name.as_str())
            .await
            .ok()
            .flatten();
        let active_meta = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .ok()
            .flatten();
        let active_status = match &active_meta {
            Some(p) => resolved_status_from_provider_profile(p),
            None => self.memory_status()?,
        };
        let runtime_impl = self.runtime_implementation()?;
        let status_view = self.status_view(
            &active_status,
            runtime_impl,
            active_meta.map(|p| p.profile_name.as_str().to_owned()),
            latest_check.as_ref().map(|c| c.status.as_str().to_owned()),
        );
        let profile_view = SharedProviderProfileView {
            profile_name: saved_meta.profile.profile_name.as_str().to_owned(),
            provider: saved_meta.profile.provider.clone(),
            active_model: saved_meta.profile.active_model.clone(),
            base_url: saved_meta.profile.base_url.clone(),
            model_count: saved_meta.profile.allowed_models.len(),
            latest_check_status: latest_check.map(|c| c.status.as_str().to_owned()),
            revision: saved_meta.revision,
            api_format: saved_meta.profile.api_format.as_str().to_owned(),
            default_model: saved_meta.profile.default_model.clone(),
            api_key_env: saved_meta
                .profile
                .credential_ref
                .as_ref()
                .map(|r| r.as_str().to_owned()),
            secret_hint: saved_meta.secret_hint,
            api_version: saved_meta.profile.api_version.clone(),
            models: saved_meta.profile.allowed_models,
        };
        Ok(SharedProviderProfileUpsertOutcome {
            profile: profile_view,
            status: status_view,
            hot_reloaded,
        })
    }

    #[cfg(feature = "edition-personal")]
    pub(crate) async fn delete_provider_profile_workbench(
        &self,
        profile_name: &str,
        expected_revision: u64,
    ) -> Result<SharedProviderProfileDeleteOutcome, ProviderControlError> {
        let _guard = self.switch_lock.write().await;
        let parsed = ProviderProfileName::new(profile_name.to_owned())
            .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
        let had_secret = self
            .provider_profiles
            .get_provider_profile_with_meta(&parsed)
            .await
            .ok()
            .flatten()
            .is_some_and(|meta| meta.secret_hint.is_some());
        self.provider_profiles
            .delete_provider_profile_checked(&parsed, expected_revision)
            .await
            .map_err(|error| match error {
                zen_agent_adapters::ProviderProfileMutationError::NotFound => {
                    ProviderControlError::NotFound(error.to_string())
                }
                zen_agent_adapters::ProviderProfileMutationError::RevisionConflict { .. }
                | zen_agent_adapters::ProviderProfileMutationError::ActiveProfileProtected => {
                    ProviderControlError::Conflict(error.to_string())
                }
                zen_agent_adapters::ProviderProfileMutationError::InvalidInput(msg) => {
                    ProviderControlError::InvalidInput(msg)
                }
                other => ProviderControlError::Internal(other.into()),
            })?;
        if had_secret {
            if let Some(backend) = self.secret_backend.as_ref() {
                let account = crate::workbench_zenkb::provider_secret_account(parsed.as_str());
                let _ = backend.delete_secret(&account).await;
            }
        }
        let active_profile_name = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .ok()
            .flatten()
            .map(|p| p.profile_name.as_str().to_owned());
        Ok(SharedProviderProfileDeleteOutcome {
            deleted_profile_name: parsed.as_str().to_owned(),
            active_profile_name,
        })
    }

    #[cfg(feature = "edition-personal")]
    pub(crate) async fn test_provider_profile_workbench(
        &self,
        profile_name: &str,
    ) -> Result<SharedProviderProfileTestOutcome, ProviderControlError> {
        let started = std::time::Instant::now();
        let parsed = ProviderProfileName::new(profile_name.to_owned())
            .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
        let profile = self
            .provider_profiles
            .get_provider_profile_by_name(&parsed)
            .await
            .map_err(ProviderControlError::Internal)?
            .ok_or_else(|| {
                ProviderControlError::NotFound("provider profile not found".to_owned())
            })?;
        let runner = ProviderCheckRunnerImpl::new((*self.credential_env_keys).clone())
            .with_optional_secret_backend(self.secret_backend.clone());
        let run_input = zen_agent_app::ProviderCheckRunInput {
            provider: profile.provider.clone(),
            provider_family: profile.provider_family().as_str().to_owned(),
            profile_name: profile.profile_name.as_str().to_owned(),
            profile_id: profile.profile_id.0.to_string(),
            active_model: profile.active_model.clone(),
            api_format: profile.api_format.as_str().to_owned(),
            api_version: profile.api_version.clone(),
            base_url: profile.base_url.clone(),
            base_url_host_summary: profile.base_url_host_summary.clone(),
            credential_ref: profile
                .credential_ref
                .as_ref()
                .map(|r| r.as_str().to_owned()),
            trust_state: "trusted".to_owned(),
            endpoint_posture: profile.endpoint_posture(true).as_str().to_owned(),
        };
        let output = runner
            .check(run_input.clone())
            .await
            .map_err(ProviderControlError::Internal)?;
        let checked_at = OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| ProviderControlError::Internal(error.into()))?;
        let evidence = zen_agent_domain::ProviderCheckEvidence::new(
            zen_agent_domain::ProviderCheckEvidenceInput {
                provider: run_input.provider,
                provider_family: run_input.provider_family,
                profile_name: run_input.profile_name,
                profile_id: run_input.profile_id,
                active_model: run_input.active_model,
                api_format: run_input.api_format,
                api_version: run_input.api_version,
                base_url_host_summary: run_input.base_url_host_summary,
                transport: "http".to_owned(),
                credential_ref: run_input.credential_ref,
                trust_state: run_input.trust_state,
                endpoint_posture: run_input.endpoint_posture,
                checked_at: checked_at.clone(),
                status: output.status.clone(),
                reason_code: output.reason_code.clone(),
                message: output.message.clone(),
            },
        )
        .map_err(ProviderControlError::Internal)?;
        self.provider_profiles
            .record_provider_check_evidence(evidence)
            .await
            .map_err(ProviderControlError::Internal)?;
        let ok = output.status == "ready";
        Ok(SharedProviderProfileTestOutcome {
            ok,
            status: output.status.clone(),
            reason_code: output.reason_code,
            message: output.message,
            checked_at,
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            latest_check_status: output.status,
        })
    }
}
