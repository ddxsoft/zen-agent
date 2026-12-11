use super::{
    admission::{AdmittedWebInput, WebAdmission},
    contract::RetrievalToolInput,
};
use crate::RuntimeWebRetrievalDeps;
use serde::{Deserialize, Serialize};
use zen_agent_domain::{RetrievalError, WebSearchProvider};
use zen_agent_ports::ToolExecutionContext;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchApprovalRoute {
    pub version: u8,
    pub provider: WebSearchProvider,
    pub max_dispatch_units: u32,
}

pub(super) struct SelectedSearchRoute<'a> {
    pub provider: WebSearchProvider,
    pub credential_ref: &'a str,
    pub capability_revision: &'a str,
}

pub(super) async fn admit(
    deps: &RuntimeWebRetrievalDeps,
    context: &ToolExecutionContext,
    input: &RetrievalToolInput,
) -> Result<AdmittedWebInput, RetrievalError> {
    let profile = deps.config.profile();
    let admission = WebAdmission::new(Some(profile.clone()), deps.credentials.clone());
    let RetrievalToolInput::WebSearch(search) = input else {
        return admission.check(context, input).await;
    };
    let Some(config) = profile
        .search_routing
        .as_ref()
        .filter(|config| config.uses_brave())
    else {
        return admission.check(context, input).await;
    };
    if let Some(provider) = search.search_provider {
        if provider != config.primary && Some(provider) != config.fallback {
            return Err(RetrievalError::new("web.provider_not_configured"));
        }
    }
    let select = async |provider| {
        let route = match provider {
            WebSearchProvider::Tavily => SelectedSearchRoute {
                provider,
                credential_ref: &profile.credential_ref,
                capability_revision: "tavily-v1",
            },
            WebSearchProvider::Brave => {
                #[cfg(feature = "web-test-fixture")]
                {
                    let endpoint = deps.brave_search_fixture.as_ref().ok_or_else(|| {
                        RetrievalError::new("web.provider_qualification_required")
                    })?;
                    let reference = config
                        .brave_credential_ref
                        .as_deref()
                        .filter(|reference| *reference == endpoint.credential_ref().as_str())
                        .ok_or_else(|| RetrievalError::new("web.credential_missing"))?;
                    for child in super::cache::search_children(search) {
                        endpoint.preflight(&child)?;
                    }
                    SelectedSearchRoute {
                        provider,
                        credential_ref: reference,
                        capability_revision: endpoint.language_code(),
                    }
                }
                #[cfg(not(feature = "web-test-fixture"))]
                return Err(RetrievalError::new("web.provider_qualification_required"));
            }
        };
        admission.check_route(context, input, Some(route)).await
    };
    let result = select(search.search_provider.unwrap_or(config.primary)).await;
    if search.search_provider.is_none()
        && result.as_ref().is_err_and(|error| {
            matches!(
                error.reason_code(),
                "web.provider_unsupported_input"
                    | "web.credential_missing"
                    | "web.provider_qualification_required"
            )
        })
    {
        if let Some(fallback) = config.fallback {
            return select(fallback).await;
        }
    }
    result
}
