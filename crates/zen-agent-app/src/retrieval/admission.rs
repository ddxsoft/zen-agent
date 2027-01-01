use super::contract::RetrievalToolInput;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use zen_agent_adapters::{normalize_web_url, ValidatedWebConfig};
use zen_agent_core::WebRetrievalProfileConfig;
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialState, ExtractDepth,
    RetrievalError, SandboxCapability, SearchDepth, WebFetchInput, WebSearchProvider,
};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialMetadataSnapshot, CredentialPoolPort, ToolExecutionContext,
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WebApprovalBinding {
    pub config_digest: String,
    pub input_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_policy_digest: Option<String>,
    pub expires_at: time::OffsetDateTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_route: Option<super::search_routing::SearchApprovalRoute>,
}

pub(crate) struct WebAdmission {
    profile: Option<WebRetrievalProfileConfig>,
    credentials: Arc<dyn CredentialPoolPort>,
}
pub(crate) struct AdmittedWebInput {
    config_digest: String,
    input_digest: String,
    estimated_credits: u32,
    context: ToolExecutionContext,
    input: RetrievalToolInput,
    search_route: Option<super::search_routing::SearchApprovalRoute>,
}

/// Keep the serialization contract of the profile embedded in existing web
/// approval bindings. Retrieval cache settings have their own configuration.
#[derive(serde::Serialize)]
struct WebApprovalProfile<'a> {
    enabled: bool,
    provider: &'a str,
    credential_ref: &'a str,
    allow_advanced: bool,
    session_credit_limit: u32,
    runtime_credit_limit: u32,
    request_timeout_secs: u64,
    connect_timeout_secs: u64,
    max_response_bytes: u64,
}

impl<'a> From<&'a WebRetrievalProfileConfig> for WebApprovalProfile<'a> {
    fn from(profile: &'a WebRetrievalProfileConfig) -> Self {
        Self {
            enabled: profile.enabled,
            provider: &profile.provider,
            credential_ref: &profile.credential_ref,
            allow_advanced: profile.allow_advanced,
            session_credit_limit: profile.session_credit_limit,
            runtime_credit_limit: profile.runtime_credit_limit,
            request_timeout_secs: profile.request_timeout_secs,
            connect_timeout_secs: profile.connect_timeout_secs,
            max_response_bytes: profile.max_response_bytes,
        }
    }
}
impl WebAdmission {
    pub(crate) async fn fixed_tavily_configuration_digest(&self)->Result<String,RetrievalError>{
        let profile=self.profile.as_ref().filter(|p|p.enabled && p.provider=="tavily" && p.search_routing.is_none())
            .ok_or_else(||RetrievalError::new("web.provider_qualification_required"))?;
        let config=ValidatedWebConfig::try_from(profile)?;
        let metadata=self.ready_credential(&profile.credential_ref,WebSearchProvider::Tavily).await?;
        digest(&(WebApprovalProfile::from(config.profile()),metadata.credential_ref,metadata.kind,
            metadata.scope,metadata.source,metadata.state,metadata.rotation_hint))
    }
    pub(crate) fn new(
        profile: Option<WebRetrievalProfileConfig>,
        credentials: Arc<dyn CredentialPoolPort>,
    ) -> Self {
        Self {
            profile,
            credentials,
        }
    }
    pub(crate) async fn check(
        &self,
        context: &ToolExecutionContext,
        input: &RetrievalToolInput,
    ) -> Result<AdmittedWebInput, RetrievalError> {
        self.check_route(context, input, None).await
    }

    pub(super) async fn check_route(
        &self,
        context: &ToolExecutionContext,
        input: &RetrievalToolInput,
        route: Option<super::search_routing::SelectedSearchRoute<'_>>,
    ) -> Result<AdmittedWebInput, RetrievalError> {
        self.check_with_scope(context, input, route, false).await
    }

    pub(super) async fn check_delegated(
        &self,
        context: &ToolExecutionContext,
        input: &RetrievalToolInput,
    ) -> Result<AdmittedWebInput, RetrievalError> {
        self.check_with_scope(context, input, None, true).await
    }

    async fn check_with_scope(
        &self,
        context: &ToolExecutionContext,
        input: &RetrievalToolInput,
        route: Option<super::search_routing::SelectedSearchRoute<'_>>,
        delegated: bool,
    ) -> Result<AdmittedWebInput, RetrievalError> {
        // This internal component is called after policy/approval by the M4 runtime.
        // Network capability and readiness alone do not grant approval or dispatch.
        let profile = self
            .profile
            .as_ref()
            .filter(|p| p.enabled)
            .ok_or_else(|| RetrievalError::new("web.setup_needed"))?;
        let config = ValidatedWebConfig::try_from(profile)?;
        if !context.sandbox_profile.allows(SandboxCapability::Network) {
            return Err(RetrievalError::new("web.network_denied"));
        }
        let provider = route.as_ref().map_or(WebSearchProvider::Tavily, |route| route.provider);
        let (input, estimated_credits) = match input {
            RetrievalToolInput::WebSearch(input) => {
                let normalized = if delegated {
                    input.clone().normalized_for_delegation()?
                } else {
                    input.clone().normalized()?
                };
                if route.is_none() && normalized.search_provider == Some(WebSearchProvider::Brave) {
                    return Err(RetrievalError::new("web.provider_qualification_required"));
                }
                let advanced = normalized.search_depth == SearchDepth::Advanced;
                if advanced && !profile.allow_advanced {
                    return Err(RetrievalError::new("web.advanced_disabled"));
                }
                let (queries, tavily_credits) = search_preview(&normalized);
                let estimated_credits = if provider == WebSearchProvider::Brave {
                    queries as u32
                } else {
                    tavily_credits
                };
                (RetrievalToolInput::WebSearch(normalized), estimated_credits)
            }
            RetrievalToolInput::WebFetch(WebFetchInput::Initial {
                extract,
                max_output_bytes,
            }) => {
                zen_agent_domain::validate_output_bytes(*max_output_bytes)?;
                let extract = normalized_extract(extract)?;
                let advanced = extract.extract_depth == ExtractDepth::Advanced;
                if advanced && !profile.allow_advanced {
                    return Err(RetrievalError::new("web.advanced_disabled"));
                }
                let estimate = extract_credits(&extract);
                (
                    RetrievalToolInput::WebFetch(WebFetchInput::Initial {
                        extract,
                        max_output_bytes: *max_output_bytes,
                    }),
                    estimate,
                )
            }
            RetrievalToolInput::WebFetch(WebFetchInput::Continue {
                cursor,
                max_output_bytes,
            }) => {
                zen_agent_domain::validate_output_bytes(*max_output_bytes)?;
                if cursor.trim().is_empty() || cursor.len() > 128 {
                    return Err(zen_agent_domain::invalid_argument());
                }
                (input.clone(), 0)
            }
            _ => return Err(zen_agent_domain::invalid_argument()),
        };
        let reference = route.as_ref().map_or(profile.credential_ref.as_str(), |route| route.credential_ref);
        let metadata = self.ready_credential(reference, provider).await?;
        let config_binding = (
            WebApprovalProfile::from(config.profile()),
            metadata.credential_ref,
            metadata.kind,
            metadata.scope,
            metadata.source,
            metadata.state,
            metadata.rotation_hint,
        );
        let search_route = route.as_ref().map(|route| super::search_routing::SearchApprovalRoute {
            version: 2,
            provider: route.provider,
            max_dispatch_units: estimated_credits,
        });
        let config_digest = if let Some(route) = &route {
            digest(&("search-route-v2", &config_binding, &search_route, &profile.search_routing, route.capability_revision))?
        } else {
            digest(&config_binding)?
        };
        Ok(AdmittedWebInput {
            config_digest,
            input_digest: digest(&input)?,
            estimated_credits,
            context: context.clone(),
            input,
            search_route,
        })
    }

    async fn ready_credential(
        &self,
        reference: &str,
        provider: WebSearchProvider,
    ) -> Result<CredentialMetadataSnapshot, RetrievalError> {
        let credential_ref = CredentialReference::new(reference)
            .map_err(|_| RetrievalError::new("web.credential_missing"))?;
        let metadata = self
            .credentials
            .get_metadata(CredentialLookupRequest {
                credential_ref: credential_ref.clone(),
            })
            .await
            .map_err(|_| RetrievalError::new("web.credential_missing"))?
            .ok_or_else(|| RetrievalError::new("web.credential_missing"))?;
        if metadata.credential_ref != credential_ref
            || metadata.state != CredentialState::Configured
            || metadata.scope != CredentialScope::Provider
            || !matches!(
                metadata.kind,
                CredentialKind::ApiKey | CredentialKind::BearerToken
            )
            || (provider == WebSearchProvider::Brave
                && (metadata.kind != CredentialKind::ApiKey
                    || metadata.rotation_hint.as_deref().is_none_or(str::is_empty)))
        {
            return Err(RetrievalError::new("web.credential_missing"));
        }
        Ok(metadata)
    }
}

fn normalized_extract(
    input: &zen_agent_domain::WebExtractInput,
) -> Result<zen_agent_domain::WebExtractInput, RetrievalError> {
    let mut extract = input.clone().normalized()?;
    extract.urls = extract
        .urls
        .iter()
        .map(|url| normalize_web_url(url))
        .collect::<Result<_, _>>()?;
    extract.validate()?; // Canonical duplicates are also invalid.
    Ok(extract)
}

pub(crate) fn search_preview(input: &zen_agent_domain::WebSearchInput) -> (usize, u32) {
    let count = input.queries.as_ref().map_or(1, Vec::len);
    let credits_per_query = if input.search_depth == SearchDepth::Advanced {
        2
    } else {
        1
    };
    (count, count as u32 * credits_per_query)
}

pub(crate) fn extract_credits(input: &zen_agent_domain::WebExtractInput) -> u32 {
    let depth_cost = if input.extract_depth == ExtractDepth::Advanced {
        2
    } else {
        1
    };
    input.urls.len().div_ceil(5) as u32 * depth_cost
}

fn digest(value: &impl serde::Serialize) -> Result<String, RetrievalError> {
    let bytes = serde_json::to_vec(value).map_err(|_| zen_agent_domain::invalid_argument())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

/// Bind the original normalized request and the policy separately from the
/// effective input. Clamping must never make distinct approvals interchangeable.
pub(super) fn apply_search_policy(
    input: &mut RetrievalToolInput,
    overrides: Option<&crate::WebSearchPolicyOverrides>,
) -> Result<Option<String>, RetrievalError> {
    let (RetrievalToolInput::WebSearch(search), Some(policy)) = (input, overrides) else {
        return Ok(None);
    };
    let original = digest(&(
        "workbench-search-v1",
        &*search,
        policy.max_results,
        &policy.safe_search,
        &policy.allowed_domains,
        &policy.blocked_domains,
    ))?;
    search.max_results = search.max_results.min(policy.max_results.clamp(1, 20));
    if !policy.allowed_domains.is_empty() {
        if search.include_domains.is_empty() {
            search.include_domains.clone_from(&policy.allowed_domains);
        } else {
            search
                .include_domains
                .retain(|d| policy.allowed_domains.contains(d));
            // Empty means unrestricted to the provider, never an empty intersection.
            if search.include_domains.is_empty() {
                return Err(RetrievalError::new("web.scope_denied"));
            }
        }
    }
    for domain in &policy.blocked_domains {
        if !search.exclude_domains.contains(domain) {
            search.exclude_domains.push(domain.clone());
        }
    }
    Ok(Some(original))
}

/// Revalidates the persisted web binding before a scoped policy approval is
/// consumed. The binding is server-sealed, so an expired or drifted input must
/// fail before any network dispatch.
pub(crate) fn verify_policy_web_binding(
    tool_name: &str,
    input_json: &str,
    binding_json: Option<&str>,
    runtime: Option<&crate::ReloadableWebRetrievalRuntime>,
    now: time::OffsetDateTime,
) -> anyhow::Result<()> {
    let Some(raw) = binding_json else {
        if matches!(tool_name, "native.web.search" | "native.web.fetch") {
            anyhow::bail!("web.approval_required");
        }
        return Ok(());
    };
    let binding: WebApprovalBinding =
        serde_json::from_str(raw).map_err(|_| anyhow::anyhow!("web.approval_changed"))?;
    anyhow::ensure!(
        binding.search_route.as_ref().is_none_or(|route| route.version == 2 && tool_name == "native.web.search"),
        "web.approval_changed"
    );
    if binding.expires_at <= now || binding.expires_at > now + time::Duration::minutes(15) {
        anyhow::bail!("web.approval_expired");
    }
    let mut input = crate::retrieval::contract::parse_retrieval_input(tool_name, input_json)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    if let RetrievalToolInput::WebFetch(WebFetchInput::Initial { extract, .. }) = &mut input {
        *extract = normalized_extract(extract)?;
    }
    let snapshot = runtime.and_then(|web| web.snapshot());
    let policy_digest = apply_search_policy(
        &mut input,
        snapshot
            .as_ref()
            .and_then(|deps| deps.search_policy_overrides.as_ref()),
    )
    .map_err(|_| anyhow::anyhow!("web.approval_changed"))?;
    anyhow::ensure!(
        policy_digest == binding.search_policy_digest,
        "web.approval_changed"
    );
    if let RetrievalToolInput::WebSearch(search) = &mut input {
        *search = search.clone().normalized()?;
    }
    let current = digest(&input).map_err(|error| anyhow::anyhow!(error.to_string()))?;
    if current != binding.input_digest {
        anyhow::bail!("web.approval_changed");
    }
    Ok(())
}

impl AdmittedWebInput {
    pub(crate) fn binding(&self, now: time::OffsetDateTime) -> WebApprovalBinding {
        WebApprovalBinding {
            config_digest: self.config_digest.clone(),
            input_digest: self.input_digest.clone(),
            search_policy_digest: None,
            expires_at: now + time::Duration::minutes(15),
            search_route: self.search_route.clone(),
        }
    }
    pub(crate) fn verify_binding(
        &self,
        binding: Option<&WebApprovalBinding>,
        now: time::OffsetDateTime,
    ) -> Result<(), RetrievalError> {
        let binding = binding.ok_or_else(|| RetrievalError::new("web.approval_required"))?;
        if binding.expires_at <= now || binding.expires_at > now + time::Duration::minutes(15) {
            return Err(RetrievalError::new("web.approval_expired"));
        }
        if binding.config_digest != self.config_digest || binding.input_digest != self.input_digest
            || binding.search_route != self.search_route
        {
            return Err(RetrievalError::new("web.approval_changed"));
        }
        Ok(())
    }
    pub(crate) fn input(&self) -> &RetrievalToolInput {
        &self.input
    }
    pub(super) fn search_provider(&self) -> WebSearchProvider {
        self.search_route.as_ref().map_or(WebSearchProvider::Tavily, |route| route.provider)
    }
    pub(crate) fn reserve_credits(
        &self,
        budget: &super::budget::WebCreditBudget,
    ) -> Result<Option<super::budget::WebCreditReservation>, RetrievalError> {
        if self.estimated_credits == 0 {
            return Ok(None);
        }
        budget
            .try_reserve(
                &self.context.workspace_id,
                &self.context.session_id,
                self.estimated_credits,
            )
            .map(Some)
    }
    pub(crate) fn evidence(&self) -> (String, String, u32) {
        (
            self.config_digest.clone(),
            self.input_digest.clone(),
            self.estimated_credits,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::budget::WebCreditBudget;
    use super::super::contract::parse_retrieval_input;
    use super::*;
    fn admitted(name: &str, json: &str, credits: u32) -> AdmittedWebInput {
        AdmittedWebInput {
            config_digest: String::new(),
            input_digest: String::new(),
            estimated_credits: credits,
            context: ToolExecutionContext::test_default(),
            input: parse_retrieval_input(name, json).unwrap(),
            search_route: None,
        }
    }
    #[test]
    fn retrieval_budget_admission_reserves_trusted_identity_and_estimate() {
        let budget = WebCreditBudget::new(20, 200);
        let input = admitted(
            "native.web.search",
            r#"{"query":"Rust","search_depth":"advanced"}"#,
            2,
        );
        let mut reservation = input.reserve_credits(&budget).unwrap().unwrap();
        reservation.mark_dispatched();
        drop(reservation);
        assert_eq!(
            budget
                .usage(&input.context.workspace_id, &input.context.session_id)
                .session_used,
            2
        );
        assert_eq!(budget.usage("wrong", "wrong").session_used, 0);
    }
    #[test]
    fn search_policy_preserves_original_identity_and_rejects_empty_intersections() {
        let policy = crate::WebSearchPolicyOverrides {
            max_results: 5,
            safe_search: "moderate".into(),
            allowed_domains: vec!["docs.rs".into()],
            blocked_domains: vec![],
        };
        let apply = |json: &str| {
            let mut input = parse_retrieval_input("native.web.search", json).unwrap();
            apply_search_policy(&mut input, Some(&policy)).map(|key| (input, key))
        };
        let (a, first) = apply(r#"{"query":"test","max_results":8}"#).unwrap();
        let (b, second) = apply(r#"{"query":"test","max_results":9}"#).unwrap();
        assert_eq!(a, b);
        assert_ne!(first, second);
        let err = apply(r#"{"query":"test","include_domains":["other.example"]}"#).unwrap_err();
        assert_eq!(err.reason_code(), "web.scope_denied");
    }

    #[test]
    fn retrieval_budget_admission_cursor_does_not_create_credit_entry() {
        let budget = WebCreditBudget::new(20, 200);
        assert!(admitted("native.web.fetch", r#"{"cursor":"issued"}"#, 0)
            .reserve_credits(&budget)
            .unwrap()
            .is_none());
        assert_eq!(budget.usage("default", "session").session_count, 0);
    }
}
