//! Production Tavily wiring, sharing the service credential pool.
use std::sync::Arc;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zen_agent_domain::{
    SessionRecord, WebResearchGrant, WebResearchGrantLimits, WebResearchGrantStatus,
    WebResearchScope, WorkspaceId,
};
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
    anyhow::ensure!(
        !profile.search_routing.as_ref().is_some_and(|routing| routing.uses_brave()),
        "web.provider_qualification_required"
    );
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

pub(crate) fn research_scope(session: &SessionRecord) -> WebResearchScope {
    WebResearchScope {
        workspace_id: WorkspaceId(session.workspace_id.clone()),
        session_id: session.session_id.clone(),
        owner_id: session.owner_id.clone(),
    }
}

pub(crate) fn unavailable_research_creation(limits: WebResearchGrantLimits) -> anyhow::Error {
    // Both service entry points require an independently verified human action.
    match limits.normalized() {
        Ok(_) => anyhow::anyhow!("web.research_interaction_unavailable"),
        Err(error) => error.into(),
    }
}

#[derive(serde::Serialize)]
pub(crate) struct WebResearchGrantView {
    grant_id: uuid::Uuid,
    authorization_revision: u64,
    status: WebResearchGrantStatus,
    expires_at: String,
    credit_cap: u32,
    credits_used: u32,
    call_cap: u32,
    calls_used: u32,
    include_domains: Vec<String>,
    exclude_domains: Vec<String>,
    allow_advanced: bool,
}

impl WebResearchGrantView {
    pub(crate) fn from_grant(grant: WebResearchGrant, now: OffsetDateTime) -> anyhow::Result<Self> {
        Ok(Self {
            status: grant.effective_status(now),
            grant_id: grant.grant_id,
            authorization_revision: grant.authorization_revision,
            expires_at: grant.expires_at.format(&Rfc3339)?,
            credit_cap: grant.credit_cap,
            credits_used: grant.credits_used,
            call_cap: grant.call_cap,
            calls_used: grant.calls_used,
            include_domains: grant.include_domains,
            exclude_domains: grant.exclude_domains,
            allow_advanced: grant.allow_advanced,
        })
    }
}

impl From<WebResearchGrantView> for zen_agent_proto::control::WebResearchGrantSnapshot {
    fn from(view: WebResearchGrantView) -> Self {
        Self {
            grant_id: view.grant_id.to_string(),
            authorization_revision: view.authorization_revision,
            status: match view.status {
                WebResearchGrantStatus::Active => "active",
                WebResearchGrantStatus::Revoked => "revoked",
                WebResearchGrantStatus::Expired => "expired",
                WebResearchGrantStatus::Exhausted => "exhausted",
            }
            .into(),
            expires_at: view.expires_at,
            credit_cap: view.credit_cap,
            credits_used: view.credits_used,
            call_cap: view.call_cap,
            calls_used: view.calls_used,
            include_domains: view.include_domains,
            exclude_domains: view.exclude_domains,
            allow_advanced: view.allow_advanced,
        }
    }
}
