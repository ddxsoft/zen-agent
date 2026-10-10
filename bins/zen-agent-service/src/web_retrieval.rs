//! Production Tavily wiring, sharing the service credential pool.
use std::sync::Arc;
use zen_agent_ports::CredentialPoolPort;
pub(crate) fn runtime_deps(
    profile: Option<&zen_agent_core::WebRetrievalProfileConfig>,
    credentials: Arc<dyn CredentialPoolPort>,
) -> anyhow::Result<Option<zen_agent_app::RuntimeWebRetrievalDeps>> {
    let Some(profile) = profile else {
        return Ok(None);
    };
    let config = zen_agent_adapters::ValidatedWebConfig::try_from(profile)?;
    if !profile.enabled {
        return Ok(None);
    }
    let port = Arc::new(zen_agent_adapters::TavilyWebRetrieval::new(
        config.clone(),
        credentials.clone(),
    )?);
    Ok(Some(zen_agent_app::RuntimeWebRetrievalDeps::new(
        config,
        port,
        credentials,
    )))
}
