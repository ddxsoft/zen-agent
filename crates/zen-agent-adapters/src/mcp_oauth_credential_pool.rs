use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialSource, CredentialState,
    ExternalSourceId, ExternalSourceKind, ExternalSourceTrustReadinessState, McpAuthorizationState,
    McpOperatorOAuthRegistrationSummary, McpServerId, SourceTransport, WorkspaceId,
};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialMetadataSnapshot, CredentialPoolPort,
    CredentialReadinessQuery, CredentialReadinessSnapshot, ExternalSourceTrustPolicyStorePort,
    McpAuthorizationStorePort, McpOAuthDeviceAuthorizationStorePort, McpOAuthTokenStorePort,
    McpOperatorStorePort, ResolvedCredentialSecret,
};

/// Public configuration only. The token binding is discovered on every lookup.
#[derive(Debug, Clone)]
pub struct McpOAuthCredentialSource {
    pub credential_ref: CredentialReference,
    pub workspace_id: WorkspaceId,
    pub server_id: McpServerId,
    pub config_digest: String,
    pub transport: SourceTransport,
    pub enabled: bool,
    pub registration: McpOperatorOAuthRegistrationSummary,
}

pub struct McpOAuthCredentialPool {
    fallback: Arc<dyn CredentialPoolPort>,
    sources: Vec<McpOAuthCredentialSource>,
    metadata: Arc<dyn McpOAuthDeviceAuthorizationStorePort>,
    authorization: Arc<dyn McpAuthorizationStorePort>,
    tokens: Arc<dyn McpOAuthTokenStorePort>,
    trust: Arc<dyn ExternalSourceTrustPolicyStorePort>,
    operator: Arc<dyn McpOperatorStorePort>,
}

impl McpOAuthCredentialPool {
    pub fn new(
        fallback: Arc<dyn CredentialPoolPort>,
        sources: Vec<McpOAuthCredentialSource>,
        metadata: Arc<dyn McpOAuthDeviceAuthorizationStorePort>,
        authorization: Arc<dyn McpAuthorizationStorePort>,
        tokens: Arc<dyn McpOAuthTokenStorePort>,
        trust: Arc<dyn ExternalSourceTrustPolicyStorePort>,
        operator: Arc<dyn McpOperatorStorePort>,
    ) -> Result<Self> {
        let mut references = std::collections::BTreeSet::new();
        for source in &sources {
            ensure!(
                references.insert(source.credential_ref.as_str()),
                "mcp.authorization.credential_conflict"
            );
            ensure!(
                matches!(
                    source.transport,
                    SourceTransport::Http | SourceTransport::Sse
                ),
                "mcp.authorization.metadata_invalid"
            );
        }
        Ok(Self {
            fallback,
            sources,
            metadata,
            authorization,
            tokens,
            trust,
            operator,
        })
    }

    async fn public_metadata(
        &self,
        source: &McpOAuthCredentialSource,
    ) -> CredentialMetadataSnapshot {
        let (state, reason) = match self.public_authorization(source).await {
            Ok(_) => (CredentialState::Configured, None),
            Err(error) => {
                let code = error.to_string();
                let state = if code == "mcp.operator.disabled" {
                    CredentialState::Disabled
                } else {
                    CredentialState::SetupNeeded
                };
                let reason = if code.starts_with("mcp.authorization.")
                    || code.starts_with("mcp.trust.")
                    || code == "mcp.operator.disabled"
                {
                    code
                } else {
                    "credential.lookup_failed".into()
                };
                (state, Some(reason))
            }
        };
        CredentialMetadataSnapshot {
            credential_ref: source.credential_ref.clone(),
            kind: CredentialKind::BearerToken,
            scope: CredentialScope::Mcp,
            source: CredentialSource::LocalEncryptedStore,
            state,
            redaction_marker: "redacted".into(),
            missing_env_key: None,
            last_checked_at: None,
            rotation_hint: None,
            reason_code: reason,
        }
    }
    // Passive metadata reads public state only; no protected token backend access.
    async fn public_authorization(
        &self,
        source: &McpOAuthCredentialSource,
    ) -> Result<zen_agent_domain::McpOAuthAuthorizationRecord> {
        ensure!(source.enabled, "mcp.operator.disabled");
        if let Some(overridden) = self
            .operator
            .get_mcp_server_enabled_override(&source.workspace_id, source.server_id.as_str())
            .await?
        {
            ensure!(overridden.enabled, "mcp.operator.disabled");
        }
        let policy = self
            .trust
            .get_trust_policy_for_source(
                ExternalSourceKind::Mcp,
                &ExternalSourceId::new(format!("mcp.{}", source.server_id.as_str()))?,
            )
            .await?
            .ok_or_else(|| anyhow!("mcp.trust.missing_policy"))?;
        ensure!(
            policy.readiness_state == ExternalSourceTrustReadinessState::Trusted,
            "mcp.trust.missing_policy"
        );
        ensure!(
            policy.allowed_transports.contains(&source.transport),
            "mcp.trust.transport_denied"
        );
        ensure!(
            policy.allow_network_egress,
            "mcp.trust.network_egress_denied"
        );
        ensure!(
            policy.allows_credential_scope(CredentialScope::Mcp),
            "mcp.trust.credential_scope_denied"
        );
        let metadata = self
            .metadata
            .current_oauth_metadata_for_server(
                &source.workspace_id,
                &source.server_id,
                &source.config_digest,
            )
            .await?
            .ok_or_else(|| anyhow!("mcp.authorization.binding_stale"))?;
        let expected = &source.registration;
        let actual = &metadata.registration;
        ensure!(
            actual.issuer() == expected.issuer
                && actual.client_id() == expected.client_id
                && actual.scopes() == expected.scopes
                && actual.audience() == expected.audience.as_deref()
                && actual.resource() == expected.resource.as_deref()
                && actual.grant_policy().as_str() == expected.grant_policy,
            "mcp.authorization.binding_stale"
        );
        let binding = actual.to_token_binding(
            source.workspace_id.clone(),
            source.server_id.clone(),
            source.config_digest.clone(),
        )?;
        let record = self
            .authorization
            .current_authorization(&binding)
            .await?
            .ok_or_else(|| anyhow!("mcp.authorization.required"))?;
        ensure!(
            record.state == McpAuthorizationState::Authorized,
            "mcp.authorization.required"
        );
        ensure!(
            record
                .expires_at
                .is_none_or(|expiry| expiry > OffsetDateTime::now_utc()),
            "mcp.authorization.refresh_required"
        );
        Ok(record)
    }
}

#[async_trait]
impl CredentialPoolPort for McpOAuthCredentialPool {
    async fn resolve_secret(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret> {
        let Some(source) = self
            .sources
            .iter()
            .find(|source| source.credential_ref == request.credential_ref)
        else {
            return self.fallback.resolve_secret(request).await;
        };
        let record = self.public_authorization(source).await?;
        let token = self
            .tokens
            .resolve_access_token(&record.binding)
            .await?
            .ok_or_else(|| anyhow!("credential.setup_needed"))?;
        // Recheck public state after touching the protected backend.
        let current = self.public_authorization(source).await?;
        ensure!(
            current.state == McpAuthorizationState::Authorized
                && current.binding == record.binding
                && current.updated_at == record.updated_at,
            "mcp.authorization.required"
        );
        Ok(ResolvedCredentialSecret::new(
            token.expose_secret().to_owned(),
        ))
    }

    async fn get_metadata(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        if let Some(source) = self
            .sources
            .iter()
            .find(|source| source.credential_ref == request.credential_ref)
        {
            return Ok(Some(self.public_metadata(source).await));
        }
        self.fallback.get_metadata(request).await
    }
    async fn list_metadata(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        let mut metadata = self.fallback.list_metadata(query.clone()).await?;
        if query
            .scope
            .is_none_or(|scope| scope == CredentialScope::Mcp)
        {
            for source in &self.sources {
                metadata.push(self.public_metadata(source).await);
            }
        }
        Ok(metadata)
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
