use super::*;
use zen_agent_ports::{CredentialLookupRequest, CredentialPoolPort};

fn configured(reference: &str, enabled: bool) -> Result<ResolvedServiceConfig> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let mut config = crate::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.chat_model = crate::config::ResolvedChatModelConfig::stub_default();
    config.web_retrieval = Some(zen_agent_core::WebRetrievalProfileConfig {
        enabled,
        credential_ref: reference.into(),
        ..Default::default()
    });
    Ok(config)
}

#[tokio::test]
async fn enabled_web_registers_its_own_provider_environment_metadata() -> Result<()> {
    let config = configured("tavily-main", true)?;
    let pool = credential_pool_from_config(&config, &[])?;
    let metadata = pool
        .get_metadata(CredentialLookupRequest {
            credential_ref: CredentialReference::new("tavily-main")?,
        })
        .await?;
    assert!(
        metadata.is_some(),
        "production pool must register the configured Tavily reference"
    );
    let metadata = metadata.unwrap();
    assert_eq!(metadata.scope, CredentialScope::Provider);
    assert_eq!(metadata.kind, CredentialKind::ApiKey);
    assert_eq!(metadata.source, zen_agent_domain::CredentialSource::Env);
    if metadata.state == zen_agent_domain::CredentialState::Missing {
        assert_eq!(metadata.missing_env_key.as_deref(), Some("TAVILY_API_KEY"));
    }
    Ok(())
}

#[tokio::test]
async fn disabled_web_does_not_register_an_external_credential() -> Result<()> {
    let config = configured("tavily-main", false)?;
    let pool = credential_pool_from_config(&config, &[])?;
    assert!(pool
        .get_metadata(CredentialLookupRequest {
            credential_ref: CredentialReference::new("tavily-main")?,
        })
        .await?
        .is_none());
    Ok(())
}

#[test]
fn web_cannot_alias_the_model_provider_credential() -> Result<()> {
    let mut config = configured("provider.openai-compatible.default", true)?;
    let crate::config::ResolvedChatModelConfig::Stub {
        capabilities,
        models,
        ..
    } = config.chat_model.clone()
    else {
        unreachable!()
    };
    config.chat_model = crate::config::ResolvedChatModelConfig::openai_compatible(
        "https://example.com".into(),
        "model".into(),
        "OWNED_MODEL_KEY".into(),
        30,
        capabilities,
        models,
    );
    assert!(
        credential_pool_from_config(&config, &[]).is_err(),
        "Tavily must not reuse a model credential reference"
    );
    Ok(())
}
