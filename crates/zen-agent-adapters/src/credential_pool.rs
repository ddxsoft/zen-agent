use anyhow::{bail, Result};
use async_trait::async_trait;
use std::path::PathBuf;
use time::OffsetDateTime;
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialSource, CredentialState,
};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialMetadataSnapshot, CredentialPoolPort,
    CredentialReadinessQuery, CredentialReadinessSnapshot, ResolvedCredentialSecret,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialDefinition {
    pub credential_ref: CredentialReference,
    pub kind: CredentialKind,
    pub scope: CredentialScope,
    pub source: CredentialSource,
    pub env_key: Option<String>,
    pub file_path: Option<PathBuf>,
    pub forced_state: Option<CredentialState>,
    pub reason_code: Option<String>,
    pub rotation_hint: Option<String>,
    pub disabled: bool,
}

impl CredentialDefinition {
    pub fn env(
        credential_ref: CredentialReference,
        scope: CredentialScope,
        kind: CredentialKind,
        env_key: impl Into<String>,
    ) -> Self {
        Self {
            credential_ref,
            kind,
            scope,
            source: CredentialSource::Env,
            env_key: Some(env_key.into()),
            file_path: None,
            forced_state: None,
            reason_code: None,
            rotation_hint: None,
            disabled: false,
        }
    }

    pub fn file_ref(
        credential_ref: CredentialReference,
        scope: CredentialScope,
        path: PathBuf,
    ) -> Self {
        Self {
            credential_ref,
            kind: CredentialKind::FileRef,
            scope,
            source: CredentialSource::LocalFile,
            env_key: None,
            file_path: Some(path),
            forced_state: None,
            reason_code: None,
            rotation_hint: None,
            disabled: false,
        }
    }

    pub fn test_stub(
        credential_ref: CredentialReference,
        scope: CredentialScope,
        state: CredentialState,
        reason_code: Option<String>,
    ) -> Self {
        Self {
            credential_ref,
            kind: CredentialKind::ApiKey,
            scope,
            source: CredentialSource::TestStub,
            env_key: None,
            file_path: None,
            forced_state: Some(state),
            reason_code,
            rotation_hint: None,
            disabled: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LocalCredentialPool {
    definitions: Vec<CredentialDefinition>,
}

impl LocalCredentialPool {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn new(definitions: Vec<CredentialDefinition>) -> Self {
        Self { definitions }
    }

    fn metadata_for(&self, definition: &CredentialDefinition) -> CredentialMetadataSnapshot {
        let state = definition
            .forced_state
            .unwrap_or_else(|| credential_state(definition));
        let reason_code = definition
            .reason_code
            .clone()
            .or_else(|| default_reason_code(definition, state).map(str::to_owned));
        CredentialMetadataSnapshot {
            credential_ref: definition.credential_ref.clone(),
            kind: definition.kind,
            scope: definition.scope,
            source: definition.source,
            state,
            redaction_marker: "redacted".to_owned(),
            missing_env_key: definition.env_key.clone(),
            last_checked_at: OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .ok(),
            rotation_hint: definition.rotation_hint.clone(),
            reason_code,
        }
    }
}

#[async_trait]
impl CredentialPoolPort for LocalCredentialPool {
    async fn resolve_secret(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret> {
        let credential_ref = request.credential_ref;
        let Some(definition) = self
            .definitions
            .iter()
            .find(|definition| definition.credential_ref == credential_ref)
        else {
            bail!("mcp.operator.credential.missing: {}", credential_ref.as_str());
        };

        if definition.scope != CredentialScope::Mcp {
            bail!("mcp.operator.credential.missing: {}", credential_ref.as_str());
        }
        if definition.disabled {
            bail!("credential.disabled: {}", credential_ref.as_str());
        }
        if definition.source != CredentialSource::Env {
            bail!("mcp.operator.credential.missing: {}", credential_ref.as_str());
        }
        let Some(env_key) = definition.env_key.as_deref() else {
            bail!("mcp.operator.credential.missing: {}", credential_ref.as_str());
        };
        let Some(value) = std::env::var_os(env_key).filter(|value| !value.is_empty()) else {
            bail!("mcp.operator.credential.missing: {}", credential_ref.as_str());
        };
        let Some(value) = value.into_string().ok() else {
            bail!("mcp.operator.credential.missing: {}", credential_ref.as_str());
        };

        Ok(ResolvedCredentialSecret::new(value))
    }

    async fn get_metadata(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        Ok(self
            .definitions
            .iter()
            .find(|definition| definition.credential_ref == request.credential_ref)
            .map(|definition| self.metadata_for(definition)))
    }

    async fn list_metadata(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        Ok(self
            .definitions
            .iter()
            .filter(|definition| query.scope.is_none_or(|scope| definition.scope == scope))
            .map(|definition| self.metadata_for(definition))
            .collect())
    }

    async fn readiness_snapshot(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        Ok(CredentialReadinessSnapshot::from_metadata(
            self.list_metadata(query).await?,
        ))
    }
}

fn credential_state(definition: &CredentialDefinition) -> CredentialState {
    if definition.disabled {
        return CredentialState::Disabled;
    }
    match definition.source {
        CredentialSource::Env => definition
            .env_key
            .as_deref()
            .filter(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()))
            .map(|_| CredentialState::Configured)
            .unwrap_or(CredentialState::Missing),
        CredentialSource::LocalFile => definition
            .file_path
            .as_ref()
            .and_then(|path| std::fs::metadata(path).ok())
            .filter(|metadata| metadata.is_file() && metadata.len() > 0)
            .map(|_| CredentialState::Configured)
            .unwrap_or(CredentialState::Missing),
        CredentialSource::LocalEncryptedStore => CredentialState::SetupNeeded,
        CredentialSource::TestStub => CredentialState::SetupNeeded,
    }
}

fn default_reason_code(
    definition: &CredentialDefinition,
    state: CredentialState,
) -> Option<&'static str> {
    match (definition.source, state) {
        (CredentialSource::Env, CredentialState::Missing) => Some("credential.missing_env_key"),
        (CredentialSource::LocalFile, CredentialState::Missing) => Some("credential.file_missing"),
        (_, CredentialState::Disabled) => Some("credential.disabled"),
        (_, CredentialState::Invalid) => Some("credential.invalid"),
        (_, CredentialState::SetupNeeded) => Some("credential.setup_needed"),
        _ => None,
    }
}
