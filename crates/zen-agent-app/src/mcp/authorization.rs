use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sha2::{Digest, Sha256};
use std::time::Duration as StdDuration;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    ExternalSourceId, ExternalSourceKind, McpAuthorizationState, McpOAuthAuthorizationRecord,
    McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId,
    McpOAuthDeviceAuthorizationJobState, McpOAuthGrantPolicy, McpOAuthGrantType,
    McpOAuthPkceAuthorizationJob, McpOAuthPkceAuthorizationJobId,
    McpOAuthPkceAuthorizationJobInput, McpOAuthPkceAuthorizationJobState, McpOAuthRegistration,
    McpOAuthRegistrationInput, McpOperatorOAuthRegistrationSummary, McpPkceAuthorizationReasonCode,
    McpServerId,
};
use zen_agent_ports::{
    McpAuthorizationStorePort, McpOAuthAuthorizationWorkflowPort,
    McpOAuthDeviceAuthorizationStartRequest, McpOAuthDeviceAuthorizationStorePort,
    McpOAuthDevicePollOutcome, McpOAuthDevicePollRequest, McpOAuthMetadataDiscoveryRequest,
    McpOAuthMetadataRecord, McpOAuthPkceAuthorizationStorePort,
    McpOAuthPkceAuthorizationUrlRequest, McpOAuthPkceCallbackListenerFactoryPort,
    McpOAuthPkceTokenExchangeOutcome, McpOAuthPkceTokenExchangeRequest, McpOAuthRefreshOutcome,
    McpOAuthRefreshRequest, McpOAuthRevokeRequest, McpOAuthTokenStorePort,
};

use crate::{
    app::composition::{McpPkceAuthorizationSecretMaterial, RuntimeArchitecture},
    build_bootstrap_workspace,
    mcp::operator::{digest_mcp_config, remote_trust_block_reason, McpOperatorConfigInput},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAuthorizationStartOperatorResult {
    pub server_id: String,
    pub job_id: McpOAuthDeviceAuthorizationJobId,
    pub verification_uri: String,
    pub user_code: Option<String>,
    pub expires_at: OffsetDateTime,
    pub poll_interval_secs: u64,
    pub state: McpOAuthDeviceAuthorizationJobState,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAuthorizationStatusSnapshot {
    pub server_id: String,
    pub job: Option<McpOAuthDeviceAuthorizationJob>,
    pub pkce_job: Option<McpOAuthPkceAuthorizationJob>,
    pub authorization_state: Option<McpAuthorizationState>,
    pub reason_code: String,
    pub redaction_marker: String,
    pub grant_type: Option<String>,
    pub binding_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAuthorizationPollOperatorResult {
    pub job_id: McpOAuthDeviceAuthorizationJobId,
    pub state: McpOAuthDeviceAuthorizationJobState,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAuthorizationRevokeOperatorResult {
    pub server_id: String,
    pub state: McpAuthorizationState,
    pub reason_code: String,
    pub redaction_marker: String,
}
pub type McpAuthorizationRefreshOperatorResult = McpAuthorizationRevokeOperatorResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpPkceAuthorizationStartOperatorResult {
    pub server_id: String,
    pub job_id: McpOAuthPkceAuthorizationJobId,
    pub authorization_url: String,
    pub redirect_uri: String,
    pub callback_address: String,
    pub expires_at: OffsetDateTime,
    pub state: McpOAuthPkceAuthorizationJobState,
    pub reason_code: String,
    pub grant_type: McpOAuthGrantType,
    pub redaction_marker: String,
    pub binding_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpPkceCallbackInput {
    pub authorization_code: String,
    pub state: String,
    pub redirect_uri: String,
}

pub struct McpAuthorizationAppService<'a> {
    runtime: &'a RuntimeArchitecture,
}

impl<'a> McpAuthorizationAppService<'a> {
    pub(crate) fn new(runtime: &'a RuntimeArchitecture) -> Self {
        Self { runtime }
    }

    pub async fn authorize_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> Result<McpAuthorizationStartOperatorResult> {
        let config = &self.config(server_id)?;
        self.ensure_authorization_gates(config).await?;
        let summary = config
            .oauth_registration
            .as_ref()
            .ok_or_else(|| anyhow!("mcp.authorization.metadata_invalid"))?;
        if summary.grant_policy.trim() == "authorization_code_pkce" {
            return Err(anyhow!("mcp.authorization.pkce_required"));
        }
        let workspace_id = build_bootstrap_workspace();
        let server_id = McpServerId::new(config.server_id.clone())?;
        let store = self.device_store()?;
        if let Some(job) = store
            .current_device_authorization_job(&workspace_id, &server_id)
            .await?
        {
            let live = job.expires_at > OffsetDateTime::now_utc()
                && job.binding.config_digest == config_digest_without_prefix(config)
                && self
                    .workflow()?
                    .authorization_job_status(&job.job_id)
                    .await?
                    .is_some();
            if live {
                return Ok(McpAuthorizationStartOperatorResult {
                    server_id: config.server_id.clone(),
                    job_id: job.job_id,
                    verification_uri: job.verification_uri,
                    user_code: None,
                    expires_at: job.expires_at,
                    poll_interval_secs: job.poll_interval_secs,
                    state: job.state,
                    reason_code: job
                        .reason_code
                        .unwrap_or_else(|| job.state.as_reason_code().to_owned()),
                });
            }
            store
                .mark_device_authorization_job_state(
                    &job.job_id,
                    McpOAuthDeviceAuthorizationJobState::Expired,
                    Some("mcp.authorization.device_context_lost".into()),
                    None,
                    OffsetDateTime::now_utc(),
                )
                .await?;
        }

        let workflow = self.workflow()?;
        let metadata = workflow
            .discover_metadata(McpOAuthMetadataDiscoveryRequest {
                metadata_url: format!(
                    "{}/.well-known/oauth-authorization-server",
                    summary.issuer.trim_end_matches('/')
                ),
                expected_issuer: summary.issuer.clone(),
            })
            .await
            .map_err(|_| anyhow!("mcp.authorization.metadata_invalid"))?;
        let registration = registration_from_summary(summary, metadata_digest(&metadata)?)?;
        let binding = registration.to_token_binding(
            workspace_id.clone(),
            server_id.clone(),
            config_digest_without_prefix(config),
        )?;
        store
            .upsert_oauth_metadata(McpOAuthMetadataRecord {
                workspace_id: workspace_id.clone(),
                server_id: server_id.clone(),
                registration: registration.clone(),
                config_digest: binding.config_digest.clone(),
                metadata: metadata.clone(),
                updated_at: OffsetDateTime::now_utc(),
            })
            .await?;
        let started = workflow
            .start_device_authorization(McpOAuthDeviceAuthorizationStartRequest {
                workspace_id,
                server_id,
                binding,
                metadata,
                registration,
            })
            .await?;
        store
            .upsert_device_authorization_job(started.job.clone())
            .await?;
        Ok(McpAuthorizationStartOperatorResult {
            server_id: config.server_id.clone(),
            job_id: started.job.job_id,
            verification_uri: started.verification_uri,
            user_code: Some(started.user_code),
            expires_at: started.job.expires_at,
            poll_interval_secs: started.poll_interval_secs,
            state: McpOAuthDeviceAuthorizationJobState::Pending,
            reason_code: McpOAuthDeviceAuthorizationJobState::Pending
                .as_reason_code()
                .to_owned(),
        })
    }

    pub async fn mcp_authorization_status_for_operator(
        &self,
        server_id: &str,
    ) -> Result<McpAuthorizationStatusSnapshot> {
        let config = &self.config(server_id)?;
        let workspace_id = build_bootstrap_workspace();
        let server = McpServerId::new(config.server_id.clone())?;
        let store = self.device_store()?;
        let metadata_record = store
            .current_oauth_metadata_for_server(
                &workspace_id,
                &server,
                &config_digest_without_prefix(config),
            )
            .await?;
        let pkce_job = if config
            .oauth_registration
            .as_ref()
            .map(|summary| summary.grant_policy.trim() == "authorization_code_pkce")
            .unwrap_or(false)
        {
            match self
                .runtime
                .options()
                .mcp_oauth_pkce_authorization_store
                .as_deref()
            {
                Some(store) => {
                    store
                        .current_pkce_authorization_job(&workspace_id, &server)
                        .await?
                }
                None => None,
            }
        } else {
            None
        };
        let pkce_job = pkce_job
            .filter(|job| job.binding.config_digest == config_digest_without_prefix(config));
        let authorization = match metadata_record.as_ref() {
            Some(metadata_record) => {
                let binding = metadata_record.registration.to_token_binding(
                    workspace_id.clone(),
                    server.clone(),
                    metadata_record.config_digest.clone(),
                )?;
                self.authorization_store()?
                    .current_authorization(&binding)
                    .await?
            }
            None => None,
        };
        let job = store
            .current_device_authorization_job(&workspace_id, &server)
            .await?
            .filter(|job| job.binding.config_digest == config_digest_without_prefix(config));
        let mut authorization_state = authorization
            .as_ref()
            .map(|record| record.state)
            .or_else(|| {
                pkce_job.as_ref().map(|job| match job.state {
                    McpOAuthPkceAuthorizationJobState::Pending => {
                        McpAuthorizationState::DevicePending
                    }
                    McpOAuthPkceAuthorizationJobState::Authorized => {
                        McpAuthorizationState::AuthorizationRequired
                    }
                    McpOAuthPkceAuthorizationJobState::Denied => McpAuthorizationState::Denied,
                    McpOAuthPkceAuthorizationJobState::Expired => McpAuthorizationState::Expired,
                    McpOAuthPkceAuthorizationJobState::Failed => McpAuthorizationState::Failed,
                })
            })
            .or_else(|| {
                job.as_ref().map(|job| match job.state {
                    McpOAuthDeviceAuthorizationJobState::Pending
                    | McpOAuthDeviceAuthorizationJobState::SlowDown => {
                        McpAuthorizationState::DevicePending
                    }
                    McpOAuthDeviceAuthorizationJobState::Authorized => {
                        McpAuthorizationState::AuthorizationRequired
                    }
                    McpOAuthDeviceAuthorizationJobState::Denied => McpAuthorizationState::Denied,
                    McpOAuthDeviceAuthorizationJobState::Expired => McpAuthorizationState::Expired,
                })
            });
        if let Some(record) = &authorization {
            if record.state == McpAuthorizationState::Authorized {
                authorization_state = Some(
                    if self
                        .token_store()?
                        .resolve_access_token(&record.binding)
                        .await?
                        .is_none()
                    {
                        McpAuthorizationState::AuthorizationRequired
                    } else {
                        effective_authorization_state(record, OffsetDateTime::now_utc())
                    },
                );
            }
        } else if authorization_state == Some(McpAuthorizationState::DevicePending) {
            let live = if let Some(job) = &pkce_job {
                job.expires_at > OffsetDateTime::now_utc()
                    && self
                        .runtime
                        .options()
                        .mcp_oauth_pkce_authorization_secrets
                        .lock()
                        .await
                        .contains_key(job.job_id.as_str())
            } else if let Some(job) = &job {
                job.expires_at > OffsetDateTime::now_utc()
                    && self
                        .workflow()?
                        .authorization_job_status(&job.job_id)
                        .await?
                        .is_some()
            } else {
                false
            };
            if !live {
                authorization_state = Some(McpAuthorizationState::AuthorizationRequired);
            }
        }
        if authorization_state.is_none() && config.oauth_registration.is_some() {
            authorization_state = Some(McpAuthorizationState::AuthorizationRequired);
        }
        let mut reason_code = authorization
            .as_ref()
            .and_then(|record| record.reason_code.clone())
            .or_else(|| pkce_job.as_ref().and_then(|job| job.reason_code.clone()))
            .or_else(|| {
                job.as_ref().map(|job| {
                    job.reason_code
                        .clone()
                        .unwrap_or_else(|| job.state.as_reason_code().to_owned())
                })
            })
            .unwrap_or_else(|| "mcp.authorization.status".to_owned());
        if authorization_state == Some(McpAuthorizationState::AuthorizationRequired) {
            reason_code = "mcp.authorization.required".into();
        } else if authorization_state == Some(McpAuthorizationState::RefreshRequired) {
            reason_code = "mcp.authorization.refresh_required".into();
        }
        Ok(McpAuthorizationStatusSnapshot {
            server_id: config.server_id.clone(),
            job,
            pkce_job: pkce_job.clone(),
            authorization_state,
            reason_code,
            redaction_marker: "REDACTED".to_owned(),
            grant_type: Some(
                pkce_job
                    .as_ref()
                    .map(|job| job.grant_type().as_str())
                    .unwrap_or_else(|| McpOAuthGrantType::DeviceAuthorization.as_str())
                    .to_owned(),
            ),
            binding_digest: authorization
                .as_ref()
                .map(|record| binding_digest(&record.binding))
                .or_else(|| pkce_job.as_ref().map(|job| binding_digest(&job.binding))),
        })
    }

    pub async fn authorize_mcp_server_with_pkce_for_operator(
        &self,
        server_id: &str,
    ) -> Result<McpPkceAuthorizationStartOperatorResult> {
        let config = &self.config(server_id)?;
        self.ensure_authorization_gates(config).await?;
        let summary = config
            .oauth_registration
            .as_ref()
            .ok_or_else(|| anyhow!("mcp.authorization.metadata_invalid"))?;
        if summary.grant_policy.trim() != "authorization_code_pkce" {
            return Err(anyhow!("mcp.authorization.pkce_required"));
        }

        let workspace_id = build_bootstrap_workspace();
        let server_id = McpServerId::new(config.server_id.clone())?;
        let workflow = self.workflow()?;
        if let Some(old) = self
            .pkce_store()?
            .current_pkce_authorization_job(&workspace_id, &server_id)
            .await?
        {
            let _guard = self.binding_lock(&old.binding).await;
            self.pkce_store()?
                .mark_pkce_authorization_job_state(
                    &old.job_id,
                    McpOAuthPkceAuthorizationJobState::Expired,
                    Some("mcp.authorization.replaced".into()),
                    OffsetDateTime::now_utc(),
                )
                .await?;
            self.runtime
                .options()
                .mcp_oauth_pkce_authorization_secrets
                .lock()
                .await
                .remove(old.job_id.as_str());
            self.runtime
                .options()
                .mcp_oauth_pkce_callback_sessions
                .lock()
                .await
                .remove(old.job_id.as_str());
        }
        let metadata = workflow
            .discover_metadata(McpOAuthMetadataDiscoveryRequest {
                metadata_url: format!(
                    "{}/.well-known/oauth-authorization-server",
                    summary.issuer.trim_end_matches('/')
                ),
                expected_issuer: summary.issuer.clone(),
            })
            .await
            .map_err(|_| anyhow!("mcp.authorization.metadata_invalid"))?;
        let registration = registration_from_summary(summary, metadata_digest(&metadata)?)?;
        let binding = registration.to_token_binding(
            workspace_id.clone(),
            server_id.clone(),
            config_digest_without_prefix(config),
        )?;
        self.device_store()?
            .upsert_oauth_metadata(McpOAuthMetadataRecord {
                workspace_id: workspace_id.clone(),
                server_id: server_id.clone(),
                registration: registration.clone(),
                config_digest: binding.config_digest.clone(),
                metadata: metadata.clone(),
                updated_at: OffsetDateTime::now_utc(),
            })
            .await?;

        let callback_session = self
            .pkce_callback_listener_factory()?
            .bind_random_loopback()
            .await
            .map_err(|_| anyhow!(McpPkceAuthorizationReasonCode::CallbackBindFailed.as_str()))?;
        let callback_address = callback_session.callback_address().to_owned();
        let redirect_uri = callback_session.redirect_uri().to_owned();
        let state = random_pkce_secret("state")?;
        let nonce = random_pkce_secret("nonce")?;
        let code_verifier = random_pkce_secret("verifier")?;
        let code_challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));
        let started = workflow
            .start_pkce_authorization(McpOAuthPkceAuthorizationUrlRequest {
                metadata,
                registration,
                redirect_uri: redirect_uri.clone(),
                state: state.clone(),
                nonce: nonce.clone(),
                code_challenge: code_challenge.clone(),
            })
            .await?;
        let now = OffsetDateTime::now_utc();
        let job_id = McpOAuthPkceAuthorizationJobId::new(uuid::Uuid::new_v4().to_string())?;
        let expires_at = started.expires_at.min(now + Duration::minutes(10));
        let job = McpOAuthPkceAuthorizationJob::new_pending(McpOAuthPkceAuthorizationJobInput {
            job_id: job_id.clone(),
            workspace_id,
            server_id,
            binding: binding.clone(),
            redirect_uri: redirect_uri.clone(),
            callback_address: callback_address.clone(),
            state_digest: sha256_hex(&state),
            nonce_digest: sha256_hex(&nonce),
            code_challenge_digest: sha256_hex(&code_challenge),
            expires_at,
            reason_code: Some(
                McpPkceAuthorizationReasonCode::PkceRequired
                    .as_str()
                    .to_owned(),
            ),
            now,
        })?;
        self.pkce_store()?
            .upsert_pkce_authorization_job(job.clone())
            .await?;
        self.runtime
            .options()
            .mcp_oauth_pkce_authorization_secrets
            .lock()
            .await
            .insert(
                job_id.as_str().to_owned(),
                McpPkceAuthorizationSecretMaterial {
                    server_id: job.server_id.as_str().to_owned(),
                    state,
                    nonce,
                    code_verifier,
                },
            );
        self.runtime
            .options()
            .mcp_oauth_pkce_callback_sessions
            .lock()
            .await
            .insert(job_id.as_str().to_owned(), callback_session);

        Ok(McpPkceAuthorizationStartOperatorResult {
            server_id: config.server_id.clone(),
            job_id,
            authorization_url: started.authorization_url,
            redirect_uri,
            callback_address,
            expires_at,
            state: McpOAuthPkceAuthorizationJobState::Pending,
            reason_code: McpPkceAuthorizationReasonCode::PkceRequired
                .as_str()
                .to_owned(),
            grant_type: McpOAuthGrantType::AuthorizationCodePkce,
            redaction_marker: "REDACTED".to_owned(),
            binding_digest: binding_digest(&binding),
        })
    }

    pub async fn complete_mcp_pkce_authorization_for_operator(
        &self,
        job_id: McpOAuthPkceAuthorizationJobId,
        callback: McpPkceCallbackInput,
    ) -> Result<McpAuthorizationRevokeOperatorResult> {
        let secrets = self
            .runtime
            .options()
            .mcp_oauth_pkce_authorization_secrets
            .lock()
            .await
            .remove(job_id.as_str())
            .ok_or_else(|| anyhow!(McpPkceAuthorizationReasonCode::JobReplayed.as_str()))?;
        if sha256_hex(&callback.state) != sha256_hex(&secrets.state) {
            return Err(anyhow!(
                McpPkceAuthorizationReasonCode::StateMismatch.as_str()
            ));
        }
        let workspace_id = build_bootstrap_workspace();
        let current = self
            .pkce_store()?
            .current_pkce_authorization_job(&workspace_id, &McpServerId::new(secrets.server_id)?)
            .await?;
        let job = current.ok_or_else(|| anyhow!("mcp.authorization.required"))?;
        let _guard = self.binding_lock(&job.binding).await;
        let job = self
            .pkce_store()?
            .current_pkce_authorization_job(&workspace_id, &job.server_id)
            .await?
            .ok_or_else(|| anyhow!("mcp.authorization.required"))?;
        let config = &self.config(job.server_id.as_str())?;
        self.ensure_authorization_gates(config).await?;
        if job.binding.config_digest != config_digest_without_prefix(config) {
            return Err(anyhow!("mcp.authorization.binding_mismatch"));
        }
        if sha256_hex(&secrets.nonce) != job.nonce_digest {
            return Err(anyhow!(
                McpPkceAuthorizationReasonCode::NonceMismatch.as_str()
            ));
        }
        if job.job_id != job_id || job.state != McpOAuthPkceAuthorizationJobState::Pending {
            return Err(anyhow!(McpPkceAuthorizationReasonCode::JobReplayed.as_str()));
        }
        if job.expires_at <= OffsetDateTime::now_utc() {
            return Err(anyhow!(
                McpPkceAuthorizationReasonCode::CallbackTimeout.as_str()
            ));
        }
        if callback.redirect_uri != job.redirect_uri {
            return Err(anyhow!(
                McpPkceAuthorizationReasonCode::RedirectUriInvalid.as_str()
            ));
        }

        let metadata_record = self
            .device_store()?
            .current_oauth_metadata_for_server(
                &job.workspace_id,
                &job.server_id,
                &job.binding.config_digest,
            )
            .await?
            .ok_or_else(|| anyhow!("mcp.authorization.metadata_invalid"))?;
        let outcome = self
            .workflow()?
            .exchange_pkce_authorization_code(McpOAuthPkceTokenExchangeRequest {
                binding: job.binding.clone(),
                metadata: metadata_record.metadata,
                authorization_code: callback.authorization_code,
                redirect_uri: job.redirect_uri.clone(),
                code_verifier: secrets.code_verifier,
            })
            .await?;
        let now = OffsetDateTime::now_utc();
        match outcome {
            McpOAuthPkceTokenExchangeOutcome::Authorized { token_material } => {
                self.ensure_authorization_gates(config).await?;
                let expires_at = token_material.expires_at();
                self.token_store()?
                    .store_tokens(&job.binding, token_material)
                    .await?;
                self.authorization_store()?
                    .upsert_authorization(McpOAuthAuthorizationRecord::new(
                        job.binding.clone(),
                        McpAuthorizationState::Authorized,
                        now,
                        expires_at,
                        Some("mcp.authorization.authorized".to_owned()),
                    )?)
                    .await?;
                self.pkce_store()?
                    .mark_pkce_authorization_job_state(
                        &job.job_id,
                        McpOAuthPkceAuthorizationJobState::Authorized,
                        Some("mcp.authorization.authorized".to_owned()),
                        now,
                    )
                    .await?;
                Ok(McpAuthorizationRevokeOperatorResult {
                    server_id: job.server_id.as_str().to_owned(),
                    state: McpAuthorizationState::Authorized,
                    reason_code: "mcp.authorization.authorized".to_owned(),
                    redaction_marker: "REDACTED".to_owned(),
                })
            }
            McpOAuthPkceTokenExchangeOutcome::Failed { reason_code } => {
                self.pkce_store()?
                    .mark_pkce_authorization_job_state(
                        &job.job_id,
                        McpOAuthPkceAuthorizationJobState::Failed,
                        Some(reason_code.clone()),
                        now,
                    )
                    .await?;
                Err(anyhow!(reason_code))
            }
        }
    }

    pub async fn wait_for_mcp_pkce_callback_for_operator(
        &self,
        job_id: McpOAuthPkceAuthorizationJobId,
        timeout: StdDuration,
    ) -> Result<McpAuthorizationRevokeOperatorResult> {
        let callback_session = self
            .runtime
            .options()
            .mcp_oauth_pkce_callback_sessions
            .lock()
            .await
            .remove(job_id.as_str())
            .ok_or_else(|| anyhow!(McpPkceAuthorizationReasonCode::JobReplayed.as_str()))?;
        let redirect_uri = callback_session.redirect_uri().to_owned();
        let callback = callback_session
            .wait_for_callback(timeout)
            .await
            .map_err(|err| anyhow!(stable_pkce_callback_reason(err.to_string())))?;
        self.complete_mcp_pkce_authorization_for_operator(
            job_id,
            McpPkceCallbackInput {
                authorization_code: callback.authorization_code,
                state: callback.state,
                redirect_uri,
            },
        )
        .await
    }

    pub async fn poll_mcp_authorization_for_operator(
        &self,
        job_id: McpOAuthDeviceAuthorizationJobId,
    ) -> Result<McpAuthorizationPollOperatorResult> {
        let current = self
            .device_store()?
            .device_authorization_job_by_id(&job_id)
            .await?
            .ok_or_else(|| anyhow!("mcp.authorization.required"))?;
        let _guard = self.binding_lock(&current.binding).await;
        let current = self
            .device_store()?
            .device_authorization_job_by_id(&job_id)
            .await?
            .ok_or_else(|| anyhow!("mcp.authorization.required"))?;
        let config = &self.config(current.server_id.as_str())?;
        self.ensure_authorization_gates(config).await?;
        if !matches!(
            current.state,
            McpOAuthDeviceAuthorizationJobState::Pending
                | McpOAuthDeviceAuthorizationJobState::SlowDown
        ) || current.expires_at <= OffsetDateTime::now_utc()
            || current.binding.config_digest != config_digest_without_prefix(config)
        {
            return Err(anyhow!("mcp.authorization.required"));
        }
        let outcome = self
            .workflow()?
            .poll_device_authorization(McpOAuthDevicePollRequest {
                job_id: job_id.clone(),
            })
            .await?;
        self.ensure_authorization_gates(config).await?;
        self.apply_poll_outcome(current, outcome).await
    }

    pub async fn revoke_mcp_authorization_for_operator(
        &self,
        server_id: &str,
    ) -> Result<McpAuthorizationRevokeOperatorResult> {
        let config = &self.config(server_id)?;
        self.ensure_authorization_gates(config).await?;
        let workspace_id = build_bootstrap_workspace();
        let server = McpServerId::new(config.server_id.clone())?;
        let metadata_record = self
            .device_store()?
            .current_oauth_metadata_for_server(
                &workspace_id,
                &server,
                &config_digest_without_prefix(config),
            )
            .await?
            .ok_or_else(|| anyhow!("mcp.authorization.metadata_invalid"))?;
        let binding = metadata_record.registration.to_token_binding(
            workspace_id,
            server,
            metadata_record.config_digest.clone(),
        )?;
        let _guard = self.binding_lock(&binding).await;
        let refresh_token = self
            .token_store()?
            .take_refresh_token_for_authorization(&binding)
            .await?;
        let now = OffsetDateTime::now_utc();
        self.token_store()?.delete_tokens(&binding).await?;
        if let Some(job) = self
            .device_store()?
            .current_device_authorization_job(&binding.workspace_id, &binding.server_id)
            .await?
        {
            self.device_store()?
                .mark_device_authorization_job_state(
                    &job.job_id,
                    McpOAuthDeviceAuthorizationJobState::Expired,
                    Some("mcp.authorization.revoked".into()),
                    None,
                    now,
                )
                .await?;
        }
        if let Some(store) = self
            .runtime
            .options()
            .mcp_oauth_pkce_authorization_store
            .as_deref()
        {
            if let Some(job) = store
                .current_pkce_authorization_job(&binding.workspace_id, &binding.server_id)
                .await?
            {
                store
                    .mark_pkce_authorization_job_state(
                        &job.job_id,
                        McpOAuthPkceAuthorizationJobState::Failed,
                        Some("mcp.authorization.revoked".into()),
                        now,
                    )
                    .await?;
                self.runtime
                    .options()
                    .mcp_oauth_pkce_authorization_secrets
                    .lock()
                    .await
                    .remove(job.job_id.as_str());
                self.runtime
                    .options()
                    .mcp_oauth_pkce_callback_sessions
                    .lock()
                    .await
                    .remove(job.job_id.as_str());
            }
        }
        self.authorization_store()?
            .upsert_authorization(McpOAuthAuthorizationRecord::new(
                binding.clone(),
                McpAuthorizationState::Revoked,
                now,
                None,
                Some("mcp.authorization.revoked".to_owned()),
            )?)
            .await?;

        if let Some(refresh_token) = refresh_token {
            let _ = self
                .workflow()?
                .revoke_authorization(McpOAuthRevokeRequest {
                    binding,
                    metadata: metadata_record.metadata,
                    refresh_token,
                })
                .await;
        }
        Ok(McpAuthorizationRevokeOperatorResult {
            server_id: config.server_id.clone(),
            state: McpAuthorizationState::Revoked,
            reason_code: "mcp.authorization.revoked".to_owned(),
            redaction_marker: "REDACTED".to_owned(),
        })
    }

    pub async fn refresh_mcp_authorization_for_operator(
        &self,
        server_id: &str,
    ) -> Result<McpAuthorizationRefreshOperatorResult> {
        self.refresh_authorization(server_id, true).await
    }

    async fn refresh_authorization(
        &self,
        server_id: &str,
        force: bool,
    ) -> Result<McpAuthorizationRefreshOperatorResult> {
        let config = &self.config(server_id)?;
        self.ensure_authorization_gates(config).await?;
        let workspace_id = build_bootstrap_workspace();
        let server = McpServerId::new(config.server_id.clone())?;
        let cached = self
            .device_store()?
            .current_oauth_metadata_for_server(
                &workspace_id,
                &server,
                &config_digest_without_prefix(config),
            )
            .await?
            .ok_or_else(|| anyhow!("mcp.authorization.metadata_invalid"))?;
        let binding = cached.registration.to_token_binding(
            workspace_id,
            server,
            cached.config_digest.clone(),
        )?;
        let observed = self
            .authorization_store()?
            .current_authorization(&binding)
            .await?;
        let _guard = self.binding_lock(&binding).await;
        let current = self
            .authorization_store()?
            .current_authorization(&binding)
            .await?;
        if let Some(record) = &current {
            if matches!(
                record.state,
                McpAuthorizationState::Revoked | McpAuthorizationState::Denied
            ) {
                return Err(anyhow!("mcp.authorization.required"));
            }
            let changed = observed
                .as_ref()
                .is_none_or(|old| old.updated_at != record.updated_at);
            if (!force || changed)
                && effective_authorization_state(record, OffsetDateTime::now_utc())
                    == McpAuthorizationState::Authorized
                && self
                    .token_store()?
                    .resolve_access_token(&binding)
                    .await?
                    .is_some()
            {
                return Ok(McpAuthorizationRevokeOperatorResult {
                    server_id: server_id.into(),
                    state: McpAuthorizationState::Authorized,
                    reason_code: "mcp.authorization.authorized".into(),
                    redaction_marker: "REDACTED".into(),
                });
            }
        }
        let refresh_token = self
            .token_store()?
            .take_refresh_token_for_authorization(&binding)
            .await?;
        let had_refresh_token = refresh_token.is_some();
        let outcome = match refresh_token {
            Some(refresh_token) => {
                self.workflow()?
                    .refresh_authorization(McpOAuthRefreshRequest {
                        binding: binding.clone(),
                        metadata: cached.metadata,
                        refresh_token,
                    })
                    .await?
            }
            None => McpOAuthRefreshOutcome::Failed {
                reason_code: "mcp.authorization.refresh_failed".to_owned(),
            },
        };
        let now = OffsetDateTime::now_utc();
        match outcome {
            McpOAuthRefreshOutcome::Refreshed { token_material } => {
                self.ensure_authorization_gates(config).await?;
                let expires_at = token_material.expires_at();
                self.token_store()?
                    .store_tokens(&binding, token_material)
                    .await?;
                self.authorization_store()?
                    .upsert_authorization(McpOAuthAuthorizationRecord::new(
                        binding,
                        McpAuthorizationState::Authorized,
                        now,
                        expires_at,
                        Some("mcp.authorization.authorized".to_owned()),
                    )?)
                    .await?;
                Ok(McpAuthorizationRevokeOperatorResult {
                    server_id: config.server_id.clone(),
                    state: McpAuthorizationState::Authorized,
                    reason_code: "mcp.authorization.authorized".to_owned(),
                    redaction_marker: "REDACTED".to_owned(),
                })
            }
            McpOAuthRefreshOutcome::Failed { reason_code } => {
                let state = if reason_code == "mcp.authorization.invalid_grant" {
                    McpAuthorizationState::Revoked
                } else if had_refresh_token {
                    McpAuthorizationState::RefreshRequired
                } else {
                    McpAuthorizationState::Expired
                };
                if state != McpAuthorizationState::RefreshRequired {
                    self.token_store()?.delete_tokens(&binding).await?;
                }
                self.authorization_store()?
                    .upsert_authorization(McpOAuthAuthorizationRecord::new(
                        binding,
                        state,
                        now,
                        None,
                        Some(reason_code.clone()),
                    )?)
                    .await?;
                Ok(McpAuthorizationRevokeOperatorResult {
                    server_id: config.server_id.clone(),
                    state,
                    reason_code,
                    redaction_marker: "REDACTED".to_owned(),
                })
            }
        }
    }

    pub async fn refresh_mcp_authorization_before_request_for_operator(
        &self,
        server_id: &str,
    ) -> Result<Option<McpAuthorizationRefreshOperatorResult>> {
        let status = self
            .mcp_authorization_status_for_operator(server_id)
            .await?;
        match status.authorization_state {
            Some(McpAuthorizationState::RefreshRequired) | Some(McpAuthorizationState::Expired) => {
                let refreshed = self.refresh_authorization(server_id, false).await?;
                Ok(Some(refreshed))
            }
            Some(McpAuthorizationState::Authorized) | None => Ok(None),
            Some(_) => Err(anyhow!(status.reason_code)),
        }
    }

    async fn apply_poll_outcome(
        &self,
        current: McpOAuthDeviceAuthorizationJob,
        outcome: McpOAuthDevicePollOutcome,
    ) -> Result<McpAuthorizationPollOperatorResult> {
        let now = OffsetDateTime::now_utc();
        let (state, reason_code, poll_interval_secs, token_material) = match outcome {
            McpOAuthDevicePollOutcome::Pending { .. } => (
                McpOAuthDeviceAuthorizationJobState::Pending,
                "mcp.authorization.device_pending".to_owned(),
                None,
                None,
            ),
            McpOAuthDevicePollOutcome::SlowDown {
                poll_interval_secs, ..
            } => (
                McpOAuthDeviceAuthorizationJobState::SlowDown,
                "mcp.authorization.device_slow_down".to_owned(),
                Some(poll_interval_secs),
                None,
            ),
            McpOAuthDevicePollOutcome::Authorized { token_material, .. } => (
                McpOAuthDeviceAuthorizationJobState::Authorized,
                "mcp.authorization.authorized".to_owned(),
                None,
                Some(token_material),
            ),
            McpOAuthDevicePollOutcome::Denied { .. } => (
                McpOAuthDeviceAuthorizationJobState::Denied,
                "mcp.authorization.device_denied".to_owned(),
                None,
                None,
            ),
            McpOAuthDevicePollOutcome::Expired { .. } => (
                McpOAuthDeviceAuthorizationJobState::Expired,
                "mcp.authorization.device_expired".to_owned(),
                None,
                None,
            ),
        };
        self.device_store()?
            .mark_device_authorization_job_state(
                &current.job_id,
                state,
                Some(reason_code.clone()),
                poll_interval_secs,
                now,
            )
            .await?;

        match state {
            McpOAuthDeviceAuthorizationJobState::Authorized => {
                let token_material = token_material.expect("authorized token material");
                let expires_at = token_material.expires_at();
                self.token_store()?
                    .store_tokens(&current.binding, token_material)
                    .await?;
                self.authorization_store()?
                    .upsert_authorization(McpOAuthAuthorizationRecord::new(
                        current.binding.clone(),
                        McpAuthorizationState::Authorized,
                        now,
                        expires_at,
                        Some(reason_code.clone()),
                    )?)
                    .await?;
            }
            McpOAuthDeviceAuthorizationJobState::Denied
            | McpOAuthDeviceAuthorizationJobState::Expired => {
                self.token_store()?.delete_tokens(&current.binding).await?;
                self.authorization_store()?
                    .upsert_authorization(McpOAuthAuthorizationRecord::new(
                        current.binding.clone(),
                        McpAuthorizationState::AuthorizationRequired,
                        now,
                        None,
                        Some(reason_code.clone()),
                    )?)
                    .await?;
            }
            _ => {}
        }

        Ok(McpAuthorizationPollOperatorResult {
            job_id: current.job_id,
            state,
            reason_code,
        })
    }

    async fn ensure_authorization_gates(&self, config: &McpOperatorConfigInput) -> Result<()> {
        if !config.enabled
            || !matches!(config.transport.as_str(), "http" | "sse")
            || config.oauth_registration.is_none()
        {
            return Err(anyhow!("mcp.authorization.metadata_invalid"));
        }
        let Some(store) = self
            .runtime
            .options()
            .external_source_trust_policy_store
            .as_deref()
        else {
            return Err(anyhow!("mcp.trust.missing_policy"));
        };
        let source_id = ExternalSourceId::new(format!("mcp.{}", config.server_id))?;
        let Some(policy) = store
            .get_trust_policy_for_source(ExternalSourceKind::Mcp, &source_id)
            .await?
        else {
            return Err(anyhow!("mcp.trust.missing_policy"));
        };
        if let Some(reason) = remote_trust_block_reason(&policy, &config.transport) {
            return Err(anyhow!(reason));
        }
        Ok(())
    }

    fn config(&self, server_id: &str) -> Result<McpOperatorConfigInput> {
        self.runtime
            .options()
            .mcp_operator_config_catalog_shared
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .configs
            .iter()
            .find(|config| config.server_id == server_id)
            .cloned()
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))
    }

    fn workflow(&self) -> Result<&dyn McpOAuthAuthorizationWorkflowPort> {
        self.runtime
            .options()
            .mcp_oauth_authorization_workflow
            .as_deref()
            .ok_or_else(|| anyhow!("mcp.authorization.workflow_unconfigured"))
    }

    async fn binding_lock(
        &self,
        binding: &zen_agent_domain::McpOAuthTokenBinding,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        let mut locks = self.runtime.options().mcp_oauth_binding_locks.lock().await;
        locks.retain(|_, lock| lock.strong_count() > 0);
        let key = binding_digest(binding);
        let lock = locks
            .get(&key)
            .and_then(std::sync::Weak::upgrade)
            .unwrap_or_else(|| {
                let lock = std::sync::Arc::new(tokio::sync::Mutex::new(()));
                locks.insert(key, std::sync::Arc::downgrade(&lock));
                lock
            });
        drop(locks);
        lock.lock_owned().await
    }

    fn device_store(&self) -> Result<&dyn McpOAuthDeviceAuthorizationStorePort> {
        self.runtime
            .options()
            .mcp_oauth_device_authorization_store
            .as_deref()
            .ok_or_else(|| anyhow!("mcp.authorization.store_unconfigured"))
    }

    fn pkce_store(&self) -> Result<&dyn McpOAuthPkceAuthorizationStorePort> {
        self.runtime
            .options()
            .mcp_oauth_pkce_authorization_store
            .as_deref()
            .ok_or_else(|| anyhow!("mcp.authorization.store_unconfigured"))
    }

    fn pkce_callback_listener_factory(
        &self,
    ) -> Result<&dyn McpOAuthPkceCallbackListenerFactoryPort> {
        self.runtime
            .options()
            .mcp_oauth_pkce_callback_listener_factory
            .as_deref()
            .ok_or_else(|| anyhow!(McpPkceAuthorizationReasonCode::CallbackBindFailed.as_str()))
    }

    fn authorization_store(&self) -> Result<&dyn McpAuthorizationStorePort> {
        self.runtime
            .options()
            .mcp_authorization_store
            .as_deref()
            .ok_or_else(|| anyhow!("mcp.authorization.store_unconfigured"))
    }

    fn token_store(&self) -> Result<&dyn McpOAuthTokenStorePort> {
        self.runtime
            .options()
            .mcp_oauth_token_store
            .as_deref()
            .ok_or_else(|| anyhow!("credential.setup_needed"))
    }
}

fn registration_from_summary(
    summary: &McpOperatorOAuthRegistrationSummary,
    metadata_digest: String,
) -> Result<McpOAuthRegistration> {
    McpOAuthRegistration::new(McpOAuthRegistrationInput {
        issuer: summary.issuer.clone(),
        client_id: summary.client_id.clone(),
        scopes: summary.scopes.clone(),
        audience: summary.audience.clone(),
        resource: summary.resource.clone(),
        grant_policy: McpOAuthGrantPolicy::try_from(summary.grant_policy.as_str())?,
        metadata_digest,
    })
}

fn random_pkce_secret(_label: &str) -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| anyhow!("mcp.authorization.random_unavailable"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn effective_authorization_state(
    record: &McpOAuthAuthorizationRecord,
    now: OffsetDateTime,
) -> McpAuthorizationState {
    if record.state == McpAuthorizationState::Authorized {
        if let Some(expiry) = record.expires_at {
            let lifetime = (expiry - record.updated_at).whole_seconds().max(0);
            let margin = Duration::seconds(30.min(lifetime / 2));
            if now >= expiry - margin {
                return McpAuthorizationState::RefreshRequired;
            }
        }
    }
    record.state
}

fn sha256_hex(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn stable_pkce_callback_reason(reason: String) -> String {
    for stable in [
        McpPkceAuthorizationReasonCode::CallbackBindFailed.as_str(),
        McpPkceAuthorizationReasonCode::CallbackTimeout.as_str(),
        McpPkceAuthorizationReasonCode::RedirectUriInvalid.as_str(),
        McpPkceAuthorizationReasonCode::JobReplayed.as_str(),
        McpPkceAuthorizationReasonCode::CodeExchangeFailed.as_str(),
    ] {
        if reason.contains(stable) {
            return stable.to_owned();
        }
    }
    McpPkceAuthorizationReasonCode::CallbackTimeout
        .as_str()
        .to_owned()
}

fn binding_digest(binding: &zen_agent_domain::McpOAuthTokenBinding) -> String {
    format!("sha256:{}", sha256_hex(&format!("{binding:?}")))
}

fn metadata_digest(metadata: &zen_agent_domain::McpOAuthMetadata) -> Result<String> {
    let value = serde_json::json!({
        "issuer": metadata.issuer(),
        "authorization_endpoint": metadata.authorization_endpoint(),
        "device_authorization_endpoint": metadata.device_authorization_endpoint(),
        "token_endpoint": metadata.token_endpoint(),
        "revocation_endpoint": metadata.revocation_endpoint(),
    });
    Ok(format!(
        "{:x}",
        Sha256::digest(value.to_string().as_bytes())
    ))
}

fn config_digest_without_prefix(config: &McpOperatorConfigInput) -> String {
    let digest = digest_mcp_config(config);
    digest
        .strip_prefix("sha256:")
        .unwrap_or(digest.as_str())
        .to_owned()
}

#[cfg(test)]
mod pkce_secret_tests {
    use super::*;
    #[test]
    fn verifier_has_rfc7636_length_and_unreserved_characters() {
        let verifier = random_pkce_secret("verifier").unwrap();
        assert!((43..=128).contains(&verifier.len()));
        assert!(verifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte)));
        assert_ne!(verifier, random_pkce_secret("verifier").unwrap());
    }
}
