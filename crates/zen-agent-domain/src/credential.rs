use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CredentialId(pub Uuid);

impl CredentialId {
    pub fn new_for_test(value: &str) -> Result<Self> {
        Ok(Self(Uuid::parse_str(value)?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CredentialReference(String);

impl CredentialReference {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 128
            || !value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
        {
            return Err(anyhow!(
                "credential reference must be 1-128 ASCII alnum, dash, underscore, or dot characters"
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn redacted(&self) -> String {
        format!("credential:{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CredentialKind {
    ApiKey,
    BearerToken,
    EnvVar,
    FileRef,
}

impl CredentialKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::BearerToken => "bearer_token",
            Self::EnvVar => "env_var",
            Self::FileRef => "file_ref",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CredentialScope {
    Provider,
    Mcp,
    Plugin,
    Channel,
    Workspace,
    Registry,
    Knowledge,
}

impl CredentialScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::Mcp => "mcp",
            Self::Plugin => "plugin",
            Self::Channel => "channel",
            Self::Workspace => "workspace",
            Self::Registry => "registry",
            Self::Knowledge => "knowledge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CredentialState {
    Configured,
    Missing,
    Invalid,
    Disabled,
    Rotated,
    SetupNeeded,
}

impl CredentialState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Missing => "missing",
            Self::Invalid => "invalid",
            Self::Disabled => "disabled",
            Self::Rotated => "rotated",
            Self::SetupNeeded => "setup_needed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CredentialSource {
    Env,
    LocalFile,
    LocalEncryptedStore,
    TestStub,
}

impl CredentialSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::LocalFile => "local_file",
            Self::LocalEncryptedStore => "local_encrypted_store",
            Self::TestStub => "test_stub",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CredentialRedactionPolicy {
    Full,
}

impl CredentialRedactionPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
        }
    }

    pub fn marker(self) -> &'static str {
        match self {
            Self::Full => "redacted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialAuditEvent {
    pub credential_id: CredentialId,
    pub credential_ref: CredentialReference,
    pub kind: CredentialKind,
    pub scope: CredentialScope,
    pub source: CredentialSource,
    pub state: CredentialState,
    pub redaction_policy: CredentialRedactionPolicy,
    pub redaction_marker: String,
    pub missing_env_key: Option<String>,
    pub reason_code: Option<String>,
    pub checked_at: OffsetDateTime,
}

impl CredentialAuditEvent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        credential_id: CredentialId,
        credential_ref: CredentialReference,
        kind: CredentialKind,
        scope: CredentialScope,
        source: CredentialSource,
        state: CredentialState,
        redaction_policy: CredentialRedactionPolicy,
        missing_env_key: Option<String>,
        reason_code: Option<String>,
    ) -> Result<Self> {
        if missing_env_key.as_deref().is_some_and(str::is_empty) {
            return Err(anyhow!("missing_env_key must not be empty when present"));
        }
        Ok(Self {
            credential_id,
            credential_ref,
            kind,
            scope,
            source,
            state,
            redaction_policy,
            redaction_marker: redaction_policy.marker().to_owned(),
            missing_env_key,
            reason_code,
            checked_at: OffsetDateTime::now_utc(),
        })
    }
}
