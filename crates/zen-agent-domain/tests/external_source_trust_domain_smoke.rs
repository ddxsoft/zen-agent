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

#[test]
fn mcp_trust_policy_allows_http_when_transport_and_network_egress_are_explicit() -> Result<()> {
    let policy = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000701")?,
        ExternalSourceKind::Mcp,
        ExternalSourceId::new("mcp.docs_http")?,
        vec![CredentialScope::Mcp],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::Default),
        Some("mcp-http-redaction".to_owned()),
        ExternalSourceTrustReadinessState::NeedsReview,
    )?;

    assert!(policy.allowed_transports.contains(&SourceTransport::Http));
    assert!(policy.allow_network_egress);
    Ok(())
}

#[test]
fn mcp_trust_policy_allows_sse_when_transport_and_network_egress_are_explicit() -> Result<()> {
    let policy = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000702")?,
        ExternalSourceKind::Mcp,
        ExternalSourceId::new("mcp.docs_sse")?,
        vec![CredentialScope::Mcp],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Sse],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::Default),
        Some("mcp-sse-redaction".to_owned()),
        ExternalSourceTrustReadinessState::NeedsReview,
    )?;

    assert!(policy.allowed_transports.contains(&SourceTransport::Sse));
    assert!(policy.allow_network_egress);
    Ok(())
}

#[test]
fn mcp_http_or_sse_trust_policy_requires_network_egress() -> Result<()> {
    let invalid = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000703")?,
        ExternalSourceKind::Mcp,
        ExternalSourceId::new("mcp.docs_http")?,
        vec![CredentialScope::Mcp],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        false,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::Default),
        Some("mcp-http-redaction".to_owned()),
        ExternalSourceTrustReadinessState::NeedsReview,
    );

    assert!(invalid.is_err());
    assert!(invalid.unwrap_err().to_string().contains("network egress"));
    Ok(())
}

#[test]
fn registry_trust_policy_requires_explicit_transport_and_governed_diagnostics() -> Result<()> {
    let policy = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000721")?,
        ExternalSourceKind::Registry,
        ExternalSourceId::new("registry.docs")?,
        vec![CredentialScope::Registry],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::NeverAutoApprove),
        Some("registry-redaction".to_owned()),
        ExternalSourceTrustReadinessState::NeedsReview,
    )?;

    assert_eq!(policy.source_kind.as_str(), "registry");
    assert!(policy.allowed_transports.contains(&SourceTransport::Http));
    assert!(policy.allow_network_egress);
    assert!(!policy.allow_local_process);
    Ok(())
}

#[test]
fn registry_http_trust_policy_requires_network_egress() -> Result<()> {
    let invalid = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000722")?,
        ExternalSourceKind::Registry,
        ExternalSourceId::new("registry.docs")?,
        vec![CredentialScope::Registry],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        false,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::NeverAutoApprove),
        Some("registry-redaction".to_owned()),
        ExternalSourceTrustReadinessState::NeedsReview,
    );

    assert!(invalid.unwrap_err().to_string().contains("network egress"));
    Ok(())
}

#[test]
fn provider_http_trust_policy_requires_explicit_network_egress() -> Result<()> {
    let valid = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000755")?,
        ExternalSourceKind::Provider,
        ExternalSourceId::new("provider.anthropic.default")?,
        vec![CredentialScope::Provider],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::Default),
        Some("provider-redaction".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )?;
    assert!(valid.allowed_transports.contains(&SourceTransport::Http));
    assert!(valid.allow_network_egress);

    let invalid = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000756")?,
        ExternalSourceKind::Provider,
        ExternalSourceId::new("provider.anthropic.default")?,
        vec![CredentialScope::Provider],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        false,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::Default),
        Some("provider-redaction".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    );

    assert!(invalid.unwrap_err().to_string().contains("network egress"));
    Ok(())
}

#[test]
fn channel_external_source_kind_string_is_stable() {
    assert_eq!(ExternalSourceKind::Channel.as_str(), "channel");
}

#[test]
fn channel_http_trust_policy_records_egress_posture() -> Result<()> {
    let policy = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000761")?,
        ExternalSourceKind::Channel,
        ExternalSourceId::new("channel.feishu.production")?,
        vec![CredentialScope::Channel],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::Default),
        Some("channel-redaction".to_owned()),
        ExternalSourceTrustReadinessState::NeedsReview,
    )?;

    assert!(policy.allows_credential_scope(CredentialScope::Channel));
    assert!(policy.allowed_transports.contains(&SourceTransport::Http));
    assert!(policy.allow_network_egress);
    assert!(!policy.allow_local_process);
    Ok(())
}

#[test]
fn channel_trust_evidence_rejects_raw_secret_summaries() -> Result<()> {
    let invalid = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000762")?,
        ExternalSourceKind::Channel,
        ExternalSourceId::new("channel.feishu.production")?,
        vec![CredentialScope::Channel],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::Default),
        Some("sk-live-secret".to_owned()),
        ExternalSourceTrustReadinessState::NeedsReview,
    );

    assert!(invalid.unwrap_err().to_string().contains("raw secret"));
    Ok(())
}
