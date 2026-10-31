use anyhow::{bail, Result};
use async_trait::async_trait;
use std::path::PathBuf;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialSource, CredentialState,
    McpAuthorizationState, McpOAuthTokenBinding,
};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialMetadataSnapshot, CredentialPoolPort,
    CredentialReadinessQuery, CredentialReadinessSnapshot, McpAuthorizationStorePort,
    McpOAuthTokenStorePort, ResolvedCredentialSecret,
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
    pub mcp_oauth_binding: Option<McpOAuthTokenBinding>,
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
            mcp_oauth_binding: None,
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
            mcp_oauth_binding: None,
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
            mcp_oauth_binding: None,
        }
    }

    pub fn mcp_oauth(credential_ref: CredentialReference, binding: McpOAuthTokenBinding) -> Self {
        Self {
            credential_ref,
            kind: CredentialKind::BearerToken,
            scope: CredentialScope::Mcp,
            source: CredentialSource::LocalEncryptedStore,
            env_key: None,
            file_path: None,
            forced_state: None,
            reason_code: None,
            rotation_hint: None,
            disabled: false,
            mcp_oauth_binding: Some(binding),
        }
    }
}

#[derive(Clone, Default)]
pub struct LocalCredentialPool {
    definitions: Vec<CredentialDefinition>,
    provider_env_api_key: Option<CredentialReference>,
    knowledge_env_bearer_tokens: std::collections::BTreeSet<String>,
    mcp_authorization_store: Option<Arc<dyn McpAuthorizationStorePort>>,
    mcp_oauth_token_store: Option<Arc<dyn McpOAuthTokenStorePort>>,
}

impl LocalCredentialPool {
    /// Opt in one configured Provider/Env/ApiKey reference for a transport.
    /// Other Provider references remain metadata-only, as in the default pool.
    pub fn with_provider_env_api_key(mut self, reference: CredentialReference) -> Result<Self> {
        let definition = self
            .definitions
            .iter()
            .find(|d| d.credential_ref == reference);
        if self
            .provider_env_api_key
            .as_ref()
            .is_some_and(|r| r != &reference)
            || !definition.is_some_and(|d| {
                d.scope == CredentialScope::Provider
                    && d.source == CredentialSource::Env
                    && d.kind == CredentialKind::ApiKey
                    && !d.disabled
                    && d.env_key.as_ref().is_some_and(|key| !key.is_empty())
            })
        {
            bail!("credential.provider_env_reference_rejected");
        }
        self.provider_env_api_key = Some(reference);
        Ok(self)
    }

    /// Opt in one unique Knowledge/Env/BearerToken definition; all other scopes retain their rules.
    pub fn with_knowledge_env_bearer_token(
        mut self,
        reference: CredentialReference,
    ) -> Result<Self> {
        let mut matches = self
            .definitions
            .iter()
            .filter(|d| d.credential_ref == reference);
        let valid = matches.next().is_some_and(|d| {
            d.scope == CredentialScope::Knowledge
                && d.source == CredentialSource::Env
                && d.kind == CredentialKind::BearerToken
                && !d.disabled
                && d.env_key.as_ref().is_some_and(|key| !key.is_empty())
        });
        if !valid || matches.next().is_some() {
            bail!("credential.knowledge_env_reference_rejected");
        }
        self.knowledge_env_bearer_tokens
            .insert(reference.as_str().to_owned());
        Ok(self)
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn new(definitions: Vec<CredentialDefinition>) -> Self {
        Self {
            definitions,
            provider_env_api_key: None,
            knowledge_env_bearer_tokens: Default::default(),
            mcp_authorization_store: None,
            mcp_oauth_token_store: None,
        }
    }

    pub fn with_mcp_oauth_stores(
        definitions: Vec<CredentialDefinition>,
        mcp_authorization_store: Arc<dyn McpAuthorizationStorePort>,
        mcp_oauth_token_store: Arc<dyn McpOAuthTokenStorePort>,
    ) -> Self {
        Self {
            definitions,
            provider_env_api_key: None,
            knowledge_env_bearer_tokens: Default::default(),
            mcp_authorization_store: Some(mcp_authorization_store),
            mcp_oauth_token_store: Some(mcp_oauth_token_store),
        }
    }

    fn metadata_for(&self, definition: &CredentialDefinition) -> CredentialMetadataSnapshot {
        let state = definition.forced_state.unwrap_or_else(|| {
            if definition.source == CredentialSource::LocalEncryptedStore
                && definition.mcp_oauth_binding.is_some()
                && self.mcp_authorization_store.is_some()
                && self.mcp_oauth_token_store.is_some()
            {
                CredentialState::Configured
            } else {
                credential_state(definition)
            }
        });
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

    async fn resolve_mcp_oauth_secret(
        &self,
        definition: &CredentialDefinition,
    ) -> Result<ResolvedCredentialSecret> {
        let credential_ref = &definition.credential_ref;
        let Some(binding) = definition.mcp_oauth_binding.as_ref() else {
            bail!("mcp.authorization.required: {}", credential_ref.as_str());
        };
        let Some(authorization_store) = self.mcp_authorization_store.as_ref() else {
            bail!("credential.setup_needed: {}", credential_ref.as_str());
        };
        let Some(token_store) = self.mcp_oauth_token_store.as_ref() else {
            bail!("credential.setup_needed: {}", credential_ref.as_str());
        };

        let Some(record) = authorization_store.current_authorization(binding).await? else {
            bail!(
                "mcp.authorization.binding_stale: {}",
                credential_ref.as_str()
            );
        };
        if record.state != McpAuthorizationState::Authorized
            && record.state != McpAuthorizationState::RefreshRequired
        {
            bail!("mcp.authorization.required: {}", credential_ref.as_str());
        }
        if record
            .expires_at
            .is_some_and(|expires_at| expires_at <= OffsetDateTime::now_utc())
        {
            bail!("mcp.authorization.required: {}", credential_ref.as_str());
        }

        let Some(access_token) = token_store.resolve_access_token(binding).await? else {
            bail!("credential.setup_needed: {}", credential_ref.as_str());
        };
        Ok(ResolvedCredentialSecret::new(
            access_token.expose_secret().to_owned(),
        ))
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
            bail!(
                "mcp.operator.credential.missing: {}",
                credential_ref.as_str()
            );
        };

        if definition.scope != CredentialScope::Mcp
            && self.provider_env_api_key.as_ref() != Some(&credential_ref)
            && !self
                .knowledge_env_bearer_tokens
                .contains(credential_ref.as_str())
        {
            bail!(
                "mcp.operator.credential.missing: {}",
                credential_ref.as_str()
            );
        }
        if definition.disabled {
            bail!("credential.disabled: {}", credential_ref.as_str());
        }
        if definition.source == CredentialSource::LocalEncryptedStore {
            return self.resolve_mcp_oauth_secret(definition).await;
        }
        if definition.source != CredentialSource::Env {
            bail!(
                "mcp.operator.credential.missing: {}",
                credential_ref.as_str()
            );
        }
        let Some(env_key) = definition.env_key.as_deref() else {
            bail!(
                "mcp.operator.credential.missing: {}",
                credential_ref.as_str()
            );
        };
        let Some(value) = std::env::var_os(env_key).filter(|value| !value.is_empty()) else {
            bail!(
                "mcp.operator.credential.missing: {}",
                credential_ref.as_str()
            );
        };
        let Some(value) = value.into_string().ok() else {
            bail!(
                "mcp.operator.credential.missing: {}",
                credential_ref.as_str()
            );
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
