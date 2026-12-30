use super::*;

#[derive(Debug)]
pub(crate) enum ProviderControlError {
    InvalidInput(String),
    NotFound(String),
    Build(anyhow::Error),
    Internal(anyhow::Error),
}

impl ProviderControlError {
    pub(crate) fn into_tonic_status(self) -> tonic::Status {
        match self {
            Self::InvalidInput(message) => tonic::Status::invalid_argument(message),
            Self::NotFound(message) => tonic::Status::not_found(message),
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
            team_enforced,
        }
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
        let next_model = build_chat_model_from_provider_status(&next_status).map_err(|error| {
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
        let profiles = self
            .provider_profiles
            .list_provider_profiles()
            .await
            .map_err(ProviderControlError::Internal)?;
        let active_profile_name = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(ProviderControlError::Internal)?
            .map(|profile| profile.profile_name.as_str().to_owned());
        let profile_names: Vec<String> = profiles
            .iter()
            .map(|profile| profile.profile_name.as_str().to_owned())
            .collect();
        let latest_checks = self
            .provider_profiles
            .latest_provider_check_evidence_batch(&profile_names)
            .await
            .map_err(ProviderControlError::Internal)?;
        let mut views = Vec::with_capacity(profiles.len());
        let mut snapshots = Vec::with_capacity(profiles.len());
        for profile in &profiles {
            let latest_check = latest_checks.get(profile.profile_name.as_str());
            views.push(SharedProviderProfileView {
                profile_name: profile.profile_name.as_str().to_owned(),
                provider: profile.provider.clone(),
                active_model: profile.active_model.clone(),
                base_url: profile.base_url.clone(),
                model_count: profile.allowed_models.len(),
                latest_check_status: latest_check
                    .map(|check| check.status.as_str().to_owned()),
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
        let next_model = build_chat_model_from_provider_status(&next_status).map_err(|error| {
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
            .ok_or_else(|| ProviderControlError::NotFound("provider profile not found".to_owned()))?;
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
}
