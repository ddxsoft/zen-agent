use anyhow::Result;
use zen_agent_domain::{
    CredentialAuditEvent, CredentialId, CredentialKind, CredentialRedactionPolicy,
    CredentialReference, CredentialScope, CredentialSource, CredentialState,
};

#[test]
fn credential_vocabulary_string_values_are_stable() {
    assert_eq!(CredentialKind::ApiKey.as_str(), "api_key");
    assert_eq!(CredentialKind::BearerToken.as_str(), "bearer_token");
    assert_eq!(CredentialKind::EnvVar.as_str(), "env_var");
    assert_eq!(CredentialKind::FileRef.as_str(), "file_ref");

    assert_eq!(CredentialScope::Provider.as_str(), "provider");
    assert_eq!(CredentialScope::Mcp.as_str(), "mcp");
    assert_eq!(CredentialScope::Plugin.as_str(), "plugin");
    assert_eq!(CredentialScope::Channel.as_str(), "channel");
    assert_eq!(CredentialScope::Workspace.as_str(), "workspace");
    assert_eq!(CredentialScope::Registry.as_str(), "registry");

    assert_eq!(CredentialState::Configured.as_str(), "configured");
    assert_eq!(CredentialState::Missing.as_str(), "missing");
    assert_eq!(CredentialState::Invalid.as_str(), "invalid");
    assert_eq!(CredentialState::Disabled.as_str(), "disabled");
    assert_eq!(CredentialState::Rotated.as_str(), "rotated");
    assert_eq!(CredentialState::SetupNeeded.as_str(), "setup_needed");

    assert_eq!(CredentialSource::Env.as_str(), "env");
    assert_eq!(CredentialSource::LocalFile.as_str(), "local_file");
    assert_eq!(
        CredentialSource::LocalEncryptedStore.as_str(),
        "local_encrypted_store"
    );
    assert_eq!(CredentialSource::TestStub.as_str(), "test_stub");
}

#[test]
fn registry_credential_scope_string_is_stable() {
    assert_eq!(CredentialScope::Registry.as_str(), "registry");
}

#[test]
fn credential_scope_channel_string_is_stable() {
    assert_eq!(CredentialScope::Channel.as_str(), "channel");
}

#[test]
fn credential_reference_rejects_empty_or_unsafe_values() -> Result<()> {
    let reference = CredentialReference::new("provider.openai.default")?;
    assert_eq!(reference.as_str(), "provider.openai.default");
    assert_eq!(reference.redacted(), "credential:provider.openai.default");

    assert!(CredentialReference::new("").is_err());
    assert!(CredentialReference::new("../secret").is_err());
    assert!(CredentialReference::new("provider secret").is_err());
    assert!(CredentialReference::new("provider/openai").is_err());
    Ok(())
}

#[test]
fn redacted_credential_audit_event_never_contains_secret_material() -> Result<()> {
    let event = CredentialAuditEvent::new(
        CredentialId::new_for_test("00000000-0000-0000-0000-000000000001")?,
        CredentialReference::new("provider.stub.default")?,
        CredentialKind::ApiKey,
        CredentialScope::Provider,
        CredentialSource::Env,
        CredentialState::Missing,
        CredentialRedactionPolicy::Full,
        Some("OPENAI_API_KEY".to_owned()),
        Some("missing_env_key".to_owned()),
    )?;

    let serialized = serde_json::to_string(&event)?;
    assert!(serialized.contains("provider.stub.default"));
    assert!(serialized.contains("OPENAI_API_KEY"));
    assert!(serialized.contains("redacted"));
    assert!(!serialized.contains("sk-live-secret"));
    Ok(())
}
