use super::contract::RetrievalToolInput;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use zen_agent_adapters::{normalize_web_url, ValidatedWebConfig};
use zen_agent_core::WebRetrievalProfileConfig;
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialState, ExtractDepth,
    RetrievalError, SandboxCapability, SearchDepth, WebFetchInput,
};
use zen_agent_ports::{CredentialLookupRequest, CredentialPoolPort, ToolExecutionContext};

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
}
impl WebAdmission {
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
        let (input, estimated_credits) = match input {
            RetrievalToolInput::WebSearch(input) => {
                let normalized = input.clone().normalized()?;
                let advanced = normalized.search_depth == SearchDepth::Advanced;
                if advanced && !profile.allow_advanced {
                    return Err(zen_agent_domain::invalid_argument());
                }
                (
                    RetrievalToolInput::WebSearch(normalized),
                    if advanced { 2 } else { 1 },
                )
            }
            RetrievalToolInput::WebFetch(WebFetchInput::Initial {
                extract,
                max_output_bytes,
            }) => {
                extract.validate()?;
                zen_agent_domain::validate_output_bytes(*max_output_bytes)?;
                let mut extract = extract.clone();
                let advanced = extract.extract_depth == ExtractDepth::Advanced;
                if advanced && !profile.allow_advanced {
                    return Err(zen_agent_domain::invalid_argument());
                }
                extract.urls = extract
                    .urls
                    .iter()
                    .map(|url| normalize_web_url(url))
                    .collect::<Result<_, _>>()?;
                extract.validate()?; // Canonical duplicates are also invalid.
                (
                    RetrievalToolInput::WebFetch(WebFetchInput::Initial {
                        extract,
                        max_output_bytes: *max_output_bytes,
                    }),
                    if advanced { 2 } else { 1 },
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
        let credential_ref = CredentialReference::new(profile.credential_ref.clone())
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
        {
            return Err(RetrievalError::new("web.credential_missing"));
        }
        Ok(AdmittedWebInput {
            config_digest: digest(config.profile())?,
            input_digest: digest(&input)?,
            estimated_credits,
            context: context.clone(),
            input,
        })
    }
}
fn digest(value: &impl serde::Serialize) -> Result<String, RetrievalError> {
    let bytes = serde_json::to_vec(value).map_err(|_| zen_agent_domain::invalid_argument())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}
impl AdmittedWebInput {
    pub(crate) fn evidence(&self) -> (String, String, u32) {
        (
            self.config_digest.clone(),
            self.input_digest.clone(),
            self.estimated_credits,
        )
    }
}
