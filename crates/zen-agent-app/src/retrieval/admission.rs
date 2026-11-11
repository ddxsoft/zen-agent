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

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WebApprovalBinding {
    pub config_digest: String,
    pub input_digest: String,
    pub expires_at: time::OffsetDateTime,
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
                    return Err(RetrievalError::new("web.advanced_disabled"));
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
                    return Err(RetrievalError::new("web.advanced_disabled"));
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
            config_digest: digest(&(
                config.profile(),
                metadata.credential_ref,
                metadata.kind,
                metadata.scope,
                metadata.source,
                metadata.state,
                metadata.rotation_hint,
            ))?,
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
/// Revalidates the persisted web binding before a scoped policy approval is
/// consumed. The binding is server-sealed, so an expired or drifted input must
/// fail before any network dispatch.
pub(crate) fn verify_policy_web_binding(
    tool_name: &str,
    input_json: &str,
    binding_json: Option<&str>,
    now: time::OffsetDateTime,
) -> anyhow::Result<()> {
    let Some(raw) = binding_json else {
        return Ok(());
    };
    let binding: WebApprovalBinding =
        serde_json::from_str(raw).map_err(|_| anyhow::anyhow!("web.approval_changed"))?;
    if binding.expires_at <= now || binding.expires_at > now + time::Duration::minutes(15) {
        anyhow::bail!("web.approval_expired");
    }
    let input = crate::retrieval::contract::parse_retrieval_input(tool_name, input_json)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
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
            expires_at: now + time::Duration::minutes(15),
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
        {
            return Err(RetrievalError::new("web.approval_changed"));
        }
        Ok(())
    }
    pub(crate) fn input(&self) -> &RetrievalToolInput {
        &self.input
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
    fn retrieval_budget_admission_cursor_does_not_create_credit_entry() {
        let budget = WebCreditBudget::new(20, 200);
        assert!(admitted("native.web.fetch", r#"{"cursor":"issued"}"#, 0)
            .reserve_credits(&budget)
            .unwrap()
            .is_none());
        assert_eq!(budget.usage("default", "session").session_count, 0);
    }
}
