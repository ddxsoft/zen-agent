//! Explicit operator trust must match a profile-authorized knowledge source.
use zen_agent_adapters::ZenKbProfileAuthorizations;
use zen_agent_domain::*;
use zen_agent_proto::control::UpsertExternalSourceTrustPolicyRequest;
pub fn build_zenkb_trust_policy(
    request: UpsertExternalSourceTrustPolicyRequest,
    authorizations: &ZenKbProfileAuthorizations,
) -> Result<ExternalSourceTrustPolicy, tonic::Status> {
    let invalid = || tonic::Status::invalid_argument("knowledge.trust.policy_invalid");
    let id = KnowledgeBackendId::new(&request.source_id).map_err(|_| invalid())?;
    let config = authorizations.get(&id).ok_or_else(invalid)?;
    if request.source_kind != "knowledge"
        || !config.policy.enabled
        || request.allowed_credential_scopes != ["knowledge"]
        || request.allowed_tool_permission_levels != ["read"]
        || request.allowed_transports != ["http"]
        || !request.allow_network_egress
        || request.allow_local_process
        || request.secret_injection_mode != "env_reference_only"
        || request.diagnostics_visibility != "redacted_summary"
        || request.readiness_state != "trusted"
    {
        return Err(invalid());
    }
    ExternalSourceTrustPolicy::new(
        config.trust_policy_ref.clone(),
        ExternalSourceKind::Knowledge,
        ExternalSourceId::new(request.source_id).map_err(|_| invalid())?,
        vec![CredentialScope::Knowledge],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        None,
        ExternalSourceTrustReadinessState::Trusted,
    )
    .map_err(|_| invalid())
}
