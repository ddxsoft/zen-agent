use anyhow::Result;
use zen_agent_domain::{
    CredentialScope, ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
    ExternalSourceTrustPolicyId, ExternalSourceTrustReadinessState, SecretInjectionMode,
    SourceDiagnosticsVisibility, SourceTransport, ToolPermissionLevel, TrustApprovalRequirement,
};

#[test]
fn external_source_trust_vocabulary_string_values_are_stable() {
    assert_eq!(ExternalSourceKind::Provider.as_str(), "provider");
    assert_eq!(ExternalSourceKind::Mcp.as_str(), "mcp");
    assert_eq!(ExternalSourceKind::Plugin.as_str(), "plugin");
    assert_eq!(ExternalSourceKind::Channel.as_str(), "channel");
    assert_eq!(ExternalSourceKind::Hook.as_str(), "hook");
    assert_eq!(SourceTransport::Stdio.as_str(), "stdio");
    assert_eq!(SourceTransport::Http.as_str(), "http");
    assert_eq!(SecretInjectionMode::None.as_str(), "none");
    assert_eq!(
        SecretInjectionMode::EnvReferenceOnly.as_str(),
        "env_reference_only"
    );
    assert_eq!(
        ExternalSourceTrustReadinessState::Trusted.as_str(),
        "trusted"
    );
    assert_eq!(
        ExternalSourceTrustReadinessState::Blocked.as_str(),
        "blocked"
    );
}

#[test]
fn hook_source_trust_policy_is_additive_and_still_defaults_to_denied_scopes() -> Result<()> {
    let policy = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000063")?,
        ExternalSourceKind::Hook,
        ExternalSourceId::new("plugin.external")?,
        vec![CredentialScope::Plugin],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Local],
        false,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        TrustApprovalRequirement::Default,
        Some("hook-redaction".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )?;

    assert_eq!(policy.source_kind.as_str(), "hook");
    assert!(policy.allows_credential_scope(CredentialScope::Plugin));
    assert!(!policy.allows_credential_scope(CredentialScope::Provider));
    Ok(())
}

#[test]
fn external_source_id_rejects_empty_or_unsafe_values() -> Result<()> {
    let id = ExternalSourceId::new("provider.default")?;
    assert_eq!(id.as_str(), "provider.default");
    assert!(ExternalSourceId::new("").is_err());
    assert!(ExternalSourceId::new("../provider").is_err());
    assert!(ExternalSourceId::new("provider default").is_err());
    assert!(ExternalSourceId::new("provider/default").is_err());
    Ok(())
}

#[test]
fn trust_policy_denies_unknown_credential_scope_by_default() -> Result<()> {
    let policy = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000061")?,
        ExternalSourceKind::Provider,
        ExternalSourceId::new("provider.default")?,
        vec![CredentialScope::Provider],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Stdio],
        false,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        TrustApprovalRequirement::Default,
        Some("default-redaction".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )?;

    assert!(policy.allows_credential_scope(CredentialScope::Provider));
    assert!(!policy.allows_credential_scope(CredentialScope::Mcp));
    Ok(())
}

#[test]
fn trust_policy_validation_blocks_secret_injection_without_credential_scope() -> Result<()> {
    let invalid = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000062")?,
        ExternalSourceKind::Mcp,
        ExternalSourceId::new("mcp.docs")?,
        vec![],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Stdio],
        false,
        true,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::Always),
        Some("default-redaction".to_owned()),
        ExternalSourceTrustReadinessState::NeedsReview,
    );

    assert!(invalid.is_err());
    Ok(())
}
