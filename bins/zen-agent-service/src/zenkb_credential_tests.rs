use super::*;
use zen_agent_ports::{CredentialLookupRequest, CredentialPoolPort};

fn configured(reference: &str) -> Result<(ResolvedServiceConfig, tempfile::TempDir)> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let mut config = crate::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.chat_model = crate::config::ResolvedChatModelConfig::stub_default();
    std::fs::create_dir_all(config.profile_dir.join("knowledge"))?;
    let text = include_str!("../../../examples/knowledge/zenkb.toml").replace(
        "credential_refs = [\"zenkb-local\"]",
        &format!("credential_refs = [\"{reference}\"]"),
    );
    let text = text.replace("ZENKB_LOCAL_KEY", "ZEN_AGENT_M4_SERVICE_POOL_TEST");
    std::fs::write(config.profile_dir.join("knowledge/kb.toml"), text)?;
    Ok((config, temp))
}

#[tokio::test]
async fn knowledge_profile_is_registered_in_the_actual_service_pool() -> Result<()> {
    let (config, _temp) = configured("kb.service-test")?;
    let pool = credential_pool_from_config(&config, &[])?;
    let request = CredentialLookupRequest {
        credential_ref: CredentialReference::new("kb.service-test")?,
    };
    let metadata = pool
        .get_metadata(request.clone())
        .await?
        .expect("knowledge credential registered");
    assert_eq!(metadata.scope, CredentialScope::Knowledge);
    assert_eq!(metadata.kind, CredentialKind::BearerToken);
    assert_eq!(metadata.source, zen_agent_domain::CredentialSource::Env);
    std::env::set_var("ZEN_AGENT_M4_SERVICE_POOL_TEST", "synthetic-service-test");
    let resolved = pool.resolve_secret(request).await;
    std::env::remove_var("ZEN_AGENT_M4_SERVICE_POOL_TEST");
    assert!(resolved?.expose() == "synthetic-service-test");
    Ok(())
}

#[test]
fn knowledge_cannot_alias_web_or_provider_credentials() -> Result<()> {
    let (mut config, _temp) = configured("tavily-conflict")?;
    config.web_retrieval = Some(zen_agent_core::WebRetrievalProfileConfig {
        enabled: true,
        credential_ref: "tavily-conflict".into(),
        ..Default::default()
    });
    assert!(credential_pool_from_config(&config, &[]).is_err());
    let (mut config, _temp2) = configured("provider.openai-compatible.default")?;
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
        "UNREAD_PROVIDER_ENV".into(),
        30,
        capabilities,
        models,
    );
    assert!(credential_pool_from_config(&config, &[]).is_err());
    Ok(())
}

#[test]
fn knowledge_cannot_alias_mcp_environment_or_oauth_references() -> Result<()> {
    for oauth in [false, true] {
        let reference = if oauth {
            "mcp.oauth.docs_http"
        } else {
            "mcp.docs.key"
        };
        let (config, _temp) = configured(reference)?;
        let dir = tempfile::tempdir()?;
        let mut text="server_id = \"docs_http\"\ntransport = \"http\"\nendpoint_url = \"https://mcp.example.test/rpc\"\nread_only = true\n".to_owned();
        if oauth {
            text.push_str("[oauth]\nissuer = \"https://issuer.example\"\nclient_id = \"test-client\"\nscopes = [\"mcp.read\"]\ngrant_policy = \"device_authorization\"\n");
        } else {
            text.push_str("[[credentials]]\ncredential_ref = \"mcp.docs.key\"\nenv_key = \"UNREAD_MCP_TEST_KEY\"\n");
        }
        std::fs::write(dir.path().join("mcp.toml"), text)?;
        let report = zen_agent_adapters::load_mcp_server_configs_from_dir(dir.path())?;
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.configs.len(), 1);
        assert!(credential_pool_from_config(&config, &report.configs).is_err());
    }
    Ok(())
}

#[tokio::test]
async fn disabled_or_invalid_profiles_do_not_authorize_secret_resolution() -> Result<()> {
    let (config, _temp) = configured("kb.disabled-test")?;
    let path = config.profile_dir.join("knowledge/kb.toml");
    let text = std::fs::read_to_string(&path)?;
    for rejected in [
        text.replace("enabled = true", "enabled = false"),
        format!("{text}\nroot = \"docs\"\n"),
    ] {
        std::fs::write(&path, rejected)?;
        let pool = credential_pool_from_config(&config, &[])?;
        let request = CredentialLookupRequest {
            credential_ref: CredentialReference::new("kb.disabled-test")?,
        };
        assert!(pool.get_metadata(request.clone()).await?.is_none());
        assert!(pool.resolve_secret(request).await.is_err());
    }
    Ok(())
}
