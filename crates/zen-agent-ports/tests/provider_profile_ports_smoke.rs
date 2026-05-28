use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::{
    ProviderApiFormat, ProviderAuthSource, ProviderModelDescriptor, ProviderProfile,
    ProviderProfileId, ProviderProfileName, ProviderProfileReadinessState,
};
use zen_agent_ports::{
    ProviderProfileStorePort, SwitchActiveModelRequest, SwitchActiveProfileRequest,
};

#[derive(Clone, Default)]
struct InMemoryProviderProfileStore {
    profiles: Arc<Mutex<Vec<ProviderProfile>>>,
    active_name: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ProviderProfileStorePort for InMemoryProviderProfileStore {
    async fn upsert_provider_profile(&self, profile: ProviderProfile) -> Result<ProviderProfile> {
        profile.validate()?;
        let mut profiles = self.profiles.lock().expect("profile lock poisoned");
        profiles.retain(|item| item.profile_name != profile.profile_name);
        profiles.push(profile.clone());
        if self
            .active_name
            .lock()
            .expect("active lock poisoned")
            .is_none()
        {
            *self.active_name.lock().expect("active lock poisoned") =
                Some(profile.profile_name.as_str().to_owned());
        }
        Ok(profile)
    }

    async fn list_provider_profiles(&self) -> Result<Vec<ProviderProfile>> {
        Ok(self.profiles.lock().expect("profile lock poisoned").clone())
    }

    async fn get_provider_profile_by_name(
        &self,
        name: &ProviderProfileName,
    ) -> Result<Option<ProviderProfile>> {
        Ok(self
            .profiles
            .lock()
            .expect("profile lock poisoned")
            .iter()
            .find(|profile| &profile.profile_name == name)
            .cloned())
    }

    async fn get_active_provider_profile(&self) -> Result<Option<ProviderProfile>> {
        let active = self
            .active_name
            .lock()
            .expect("active lock poisoned")
            .clone();
        Ok(active.and_then(|name| {
            self.profiles
                .lock()
                .expect("profile lock poisoned")
                .iter()
                .find(|profile| profile.profile_name.as_str() == name)
                .cloned()
        }))
    }

    async fn switch_active_provider_profile(
        &self,
        request: SwitchActiveProfileRequest,
    ) -> Result<Option<ProviderProfile>> {
        let profile = self
            .get_provider_profile_by_name(&request.profile_name)
            .await?;
        if profile.is_some() {
            *self.active_name.lock().expect("active lock poisoned") =
                Some(request.profile_name.as_str().to_owned());
        }
        Ok(profile)
    }

    async fn switch_active_model(
        &self,
        request: SwitchActiveModelRequest,
    ) -> Result<Option<ProviderProfile>> {
        let mut profiles = self.profiles.lock().expect("profile lock poisoned");
        let Some(profile) = profiles
            .iter_mut()
            .find(|profile| profile.profile_name == request.profile_name)
        else {
            return Ok(None);
        };
        if !profile
            .allowed_models
            .iter()
            .any(|model| model.model == request.model)
        {
            anyhow::bail!("requested model is not configured");
        }
        profile.active_model = request.model;
        Ok(Some(profile.clone()))
    }
}

#[tokio::test]
async fn provider_profile_store_port_lists_switches_profile_and_model() -> Result<()> {
    let store = InMemoryProviderProfileStore::default();
    let profile = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000041")?,
        ProviderProfileName::new("local-stub")?,
        "stub".to_owned(),
        ProviderApiFormat::Stub,
        ProviderAuthSource::None,
        None,
        None,
        None,
        "stub".to_owned(),
        "stub".to_owned(),
        vec![
            ProviderModelDescriptor::new("stub", "Stub", Some(8_000), true, true),
            ProviderModelDescriptor::new("stub-alt", "Stub Alt", Some(4_000), false, true),
        ],
        "supported".to_owned(),
        None,
        "supported".to_owned(),
        None,
        8_000,
        6_000,
        ProviderProfileReadinessState::Ready,
        None,
    )?;
    store.upsert_provider_profile(profile).await?;

    assert_eq!(store.list_provider_profiles().await?.len(), 1);
    assert_eq!(
        store
            .get_active_provider_profile()
            .await?
            .expect("active")
            .profile_name
            .as_str(),
        "local-stub"
    );

    let switched = store
        .switch_active_model(SwitchActiveModelRequest {
            profile_name: ProviderProfileName::new("local-stub")?,
            model: "stub-alt".to_owned(),
        })
        .await?
        .expect("switched");
    assert_eq!(switched.active_model, "stub-alt");
    Ok(())
}
