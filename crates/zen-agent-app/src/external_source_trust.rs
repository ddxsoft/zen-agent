use zen_agent_domain::{
    CredentialScope, ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
    SourceTransport,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalSourceTrustPolicySnapshot {
    pub source_kind: String,
    pub source_id: String,
    pub allowed_credential_scopes: Vec<String>,
    pub allowed_tool_permission_levels: Vec<String>,
    pub allowed_transports: Vec<String>,
    pub allow_network_egress: bool,
    pub allow_local_process: bool,
    pub secret_injection_mode: String,
    pub diagnostics_visibility: String,
    pub approval_requirement_override: Option<String>,
    pub redaction_policy_ref: Option<String>,
    pub readiness_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalSourceTrustRequirement {
    pub source_kind: ExternalSourceKind,
    pub source_id: ExternalSourceId,
    pub requested_credential_scope: Option<CredentialScope>,
    pub requested_transport: Option<SourceTransport>,
}

pub fn build_external_source_trust_policy_snapshot(
    policy: &ExternalSourceTrustPolicy,
) -> ExternalSourceTrustPolicySnapshot {
    ExternalSourceTrustPolicySnapshot {
        source_kind: policy.source_kind.as_str().to_owned(),
        source_id: policy.source_id.as_str().to_owned(),
        allowed_credential_scopes: policy
            .allowed_credential_scopes
            .iter()
            .map(|scope| scope.as_str().to_owned())
            .collect(),
        allowed_tool_permission_levels: policy
            .allowed_tool_permission_levels
            .iter()
            .map(|level| level.as_str().to_owned())
            .collect(),
        allowed_transports: policy
            .allowed_transports
            .iter()
            .map(|transport| transport.as_str().to_owned())
            .collect(),
        allow_network_egress: policy.allow_network_egress,
        allow_local_process: policy.allow_local_process,
        secret_injection_mode: policy.secret_injection_mode.as_str().to_owned(),
        diagnostics_visibility: policy.diagnostics_visibility.as_str().to_owned(),
        approval_requirement_override: policy
            .approval_requirement_override
            .map(|requirement| requirement.as_str().to_owned()),
        redaction_policy_ref: policy.redaction_policy_ref.clone(),
        readiness_state: policy.readiness_state.as_str().to_owned(),
    }
}

pub fn build_trust_readiness_source(
    requirement: ExternalSourceTrustRequirement,
    policy: Option<&ExternalSourceTrustPolicy>,
) -> crate::ExternalSourceTrustReadinessSourceInput {
    let Some(policy) = policy else {
        return crate::ExternalSourceTrustReadinessSourceInput {
            source_kind: requirement.source_kind.as_str().to_owned(),
            source_id: requirement.source_id.as_str().to_owned(),
            readiness_state: "blocked".to_owned(),
            requested_credential_scope: requirement
                .requested_credential_scope
                .map(|scope| scope.as_str().to_owned()),
            requested_transport: requirement
                .requested_transport
                .map(|transport| transport.as_str().to_owned()),
            reason_code: Some("external_source_trust.missing_policy".to_owned()),
            ..Default::default()
        };
    };

    let requested_scope_allowed = requirement
        .requested_credential_scope
        .map(|scope| policy.allowed_credential_scopes.contains(&scope))
        .unwrap_or(true);
    let requested_transport_allowed = requirement
        .requested_transport
        .map(|transport| policy.allowed_transports.contains(&transport))
        .unwrap_or(true);
    let reason_code = if !requested_scope_allowed {
        Some("external_source_trust.credential_scope_denied".to_owned())
    } else if !requested_transport_allowed {
        Some("external_source_trust.transport_denied".to_owned())
    } else {
        None
    };
    let readiness_state = if reason_code.is_some() {
        "blocked"
    } else {
        policy.readiness_state.as_str()
    };

    crate::ExternalSourceTrustReadinessSourceInput {
        source_kind: policy.source_kind.as_str().to_owned(),
        source_id: policy.source_id.as_str().to_owned(),
        trust_policy_ref: Some(policy.source_id.as_str().to_owned()),
        readiness_state: readiness_state.to_owned(),
        allowed_credential_scopes: policy
            .allowed_credential_scopes
            .iter()
            .map(|scope| scope.as_str().to_owned())
            .collect(),
        requested_credential_scope: requirement
            .requested_credential_scope
            .map(|scope| scope.as_str().to_owned()),
        allowed_transports: policy
            .allowed_transports
            .iter()
            .map(|transport| transport.as_str().to_owned())
            .collect(),
        requested_transport: requirement
            .requested_transport
            .map(|transport| transport.as_str().to_owned()),
        allow_network_egress: policy.allow_network_egress,
        allow_local_process: policy.allow_local_process,
        secret_injection_mode: policy.secret_injection_mode.as_str().to_owned(),
        diagnostics_visibility: policy.diagnostics_visibility.as_str().to_owned(),
        approval_requirement_override: policy
            .approval_requirement_override
            .map(|requirement| requirement.as_str().to_owned()),
        redaction_policy_ref: policy.redaction_policy_ref.clone(),
        reason_code,
    }
}

pub fn build_external_source_trust_readiness_input(
    sources: Vec<crate::ExternalSourceTrustReadinessSourceInput>,
) -> crate::ExternalSourceTrustReadinessInput {
    let source_count = sources.len();
    let trusted_count = sources
        .iter()
        .filter(|source| source.readiness_state == "trusted" && source.reason_code.is_none())
        .count();
    let needs_review_count = sources
        .iter()
        .filter(|source| source.readiness_state == "needs_review")
        .count();
    let blocked_count = sources
        .iter()
        .filter(|source| source.readiness_state == "blocked" || source.reason_code.is_some())
        .count();
    let missing_policy_count = sources
        .iter()
        .filter(|source| {
            source
                .reason_code
                .as_deref()
                .is_some_and(|code| code == "external_source_trust.missing_policy")
        })
        .count();
    let reason_codes = sources
        .iter()
        .filter_map(|source| source.reason_code.clone())
        .collect();

    crate::ExternalSourceTrustReadinessInput {
        source_count,
        trusted_count,
        needs_review_count,
        blocked_count,
        missing_policy_count,
        reason_codes,
        sources,
    }
}
