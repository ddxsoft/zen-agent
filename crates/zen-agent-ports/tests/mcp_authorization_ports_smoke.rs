use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    McpAuthorizationState, McpOAuthAuthorizationRecord, McpOAuthMetadata, McpOAuthMetadataInput,
    McpOAuthPkceAuthorizationJob, McpOAuthPkceAuthorizationJobId,
    McpOAuthPkceAuthorizationJobInput, McpOAuthPkceAuthorizationJobState, McpOAuthTokenBinding,
    McpOAuthTokenBindingInput, McpOAuthTokenMaterial, McpPkceAuthorizationReasonCode, McpServerId,
    WorkspaceId,
};
use zen_agent_ports::{
    McpAuthorizationStorePort, McpOAuthAccessToken, McpOAuthPkceAuthorizationStorePort,
    McpOAuthRefreshOutcome, McpOAuthRefreshRequest, McpOAuthRefreshToken, McpOAuthRevokeOutcome,
    McpOAuthRevokeRequest, McpOAuthTokenStorePort,
};

const CONFIG_DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const CHANGED_CONFIG_DIGEST: &str =
    "2222222222222222222222222222222222222222222222222222222222222222";
const METADATA_DIGEST: &str = "3333333333333333333333333333333333333333333333333333333333333333";

fn binding_with_digests(
    config_digest: String,
    metadata_digest: String,
) -> Result<McpOAuthTokenBinding> {
    McpOAuthTokenBinding::new(McpOAuthTokenBindingInput {
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new("docs")?,
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        config_digest,
        metadata_digest,
    })
}

fn binding() -> Result<McpOAuthTokenBinding> {
    binding_with_digests(CONFIG_DIGEST.to_owned(), METADATA_DIGEST.to_owned())
}

fn hex_digest(ch: char) -> String {
    std::iter::repeat(ch).take(64).collect()
}

fn sample_pkce_job(job_id: &str, now: OffsetDateTime) -> Result<McpOAuthPkceAuthorizationJob> {
    McpOAuthPkceAuthorizationJob::new_pending(McpOAuthPkceAuthorizationJobInput {
        job_id: McpOAuthPkceAuthorizationJobId::new(job_id)?,
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new("docs")?,
        binding: binding()?,
        redirect_uri: "http://127.0.0.1:49152/oauth/callback".to_owned(),
        callback_address: "127.0.0.1:49152".to_owned(),
        state_digest: hex_digest('a'),
        nonce_digest: hex_digest('b'),
        code_challenge_digest: hex_digest('c'),
        expires_at: now + Duration::minutes(10),
        reason_code: Some(
            McpPkceAuthorizationReasonCode::PkceRequired
                .as_str()
                .to_owned(),
        ),
        now,
    })
}

fn metadata() -> Result<McpOAuthMetadata> {
    McpOAuthMetadata::new(McpOAuthMetadataInput {
        issuer: "https://issuer.example".to_owned(),
        authorization_endpoint: "https://issuer.example/authorize".to_owned(),
        device_authorization_endpoint: "https://issuer.example/device".to_owned(),
        token_endpoint: "https://issuer.example/token".to_owned(),
        revocation_endpoint: Some("https://issuer.example/revoke".to_owned()),
    })
}

#[derive(Default)]
struct FakeAuthorizationStore {
    records: Arc<Mutex<Vec<McpOAuthAuthorizationRecord>>>,
}

#[async_trait]
impl McpAuthorizationStorePort for FakeAuthorizationStore {
    async fn upsert_authorization(&self, record: McpOAuthAuthorizationRecord) -> Result<()> {
        let mut records = self.records.lock().expect("authorization lock poisoned");
        records.retain(|candidate| !candidate.binding.matches(&record.binding));
        records.push(record);
        Ok(())
    }

    async fn current_authorization(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAuthorizationRecord>> {
        Ok(self
            .records
            .lock()
            .expect("authorization lock poisoned")
            .iter()
            .find(|record| record.binding.matches(binding))
            .cloned())
    }

    async fn mark_authorization_state(
        &self,
        binding: &McpOAuthTokenBinding,
        state: McpAuthorizationState,
        reason_code: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Result<()> {
        let mut records = self.records.lock().expect("authorization lock poisoned");
        if let Some(record) = records
            .iter_mut()
            .find(|record| record.binding.matches(binding))
        {
            *record = record.clone().with_state(state, reason_code, updated_at);
        }
        Ok(())
    }
}

#[derive(Default)]
struct FakeTokenStore {
    tokens: Arc<Mutex<Vec<(McpOAuthTokenBinding, McpOAuthTokenMaterial)>>>,
}

#[async_trait]
impl McpOAuthTokenStorePort for FakeTokenStore {
    async fn store_tokens(
        &self,
        binding: &McpOAuthTokenBinding,
        material: McpOAuthTokenMaterial,
    ) -> Result<()> {
        let mut tokens = self.tokens.lock().expect("token lock poisoned");
        tokens.retain(|(candidate, _)| !candidate.matches(binding));
        tokens.push((binding.clone(), material));
        Ok(())
    }

    async fn resolve_access_token(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAccessToken>> {
        Ok(self
            .tokens
            .lock()
            .expect("token lock poisoned")
            .iter()
            .find(|(candidate, _)| candidate.matches(binding))
            .map(|(_, material)| McpOAuthAccessToken::new(material.access_token().to_owned())))
    }

    async fn take_refresh_token_for_authorization(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthRefreshToken>> {
        Ok(self
            .tokens
            .lock()
            .expect("token lock poisoned")
            .iter()
            .find(|(candidate, _)| candidate.matches(binding))
            .and_then(|(_, material)| material.refresh_token())
            .map(|value| McpOAuthRefreshToken::new(value.to_owned())))
    }

    async fn delete_tokens(&self, binding: &McpOAuthTokenBinding) -> Result<()> {
        self.tokens
            .lock()
            .expect("token lock poisoned")
            .retain(|(candidate, _)| !candidate.matches(binding));
        Ok(())
    }
}

#[derive(Default)]
struct FakePkceJobStore {
    jobs: Arc<Mutex<Vec<McpOAuthPkceAuthorizationJob>>>,
}

#[async_trait]
impl McpOAuthPkceAuthorizationStorePort for FakePkceJobStore {
    async fn upsert_pkce_authorization_job(&self, job: McpOAuthPkceAuthorizationJob) -> Result<()> {
        let mut jobs = self.jobs.lock().expect("pkce jobs lock poisoned");
        jobs.retain(|candidate| candidate.job_id != job.job_id);
        jobs.push(job);
        Ok(())
    }

    async fn current_pkce_authorization_job(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &McpServerId,
    ) -> Result<Option<McpOAuthPkceAuthorizationJob>> {
        Ok(self
            .jobs
            .lock()
            .expect("pkce jobs lock poisoned")
            .iter()
            .rev()
            .find(|job| {
                &job.workspace_id == workspace_id
                    && &job.server_id == server_id
                    && job.state == McpOAuthPkceAuthorizationJobState::Pending
            })
            .cloned())
    }

    async fn mark_pkce_authorization_job_state(
        &self,
        job_id: &McpOAuthPkceAuthorizationJobId,
        state: McpOAuthPkceAuthorizationJobState,
        reason_code: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Result<()> {
        if let Some(job) = self
            .jobs
            .lock()
            .expect("pkce jobs lock poisoned")
            .iter_mut()
            .find(|job| &job.job_id == job_id)
        {
            *job = job.clone().with_state(state, reason_code, updated_at);
        }
        Ok(())
    }
}

#[tokio::test]
async fn pkce_job_store_contract_returns_only_current_pending_job() -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let store = FakePkceJobStore::default();
    let workspace_id = WorkspaceId("default".to_owned());
    let server_id = McpServerId::new("docs")?;
    let job = sample_pkce_job("pkce-port-job", now)?;

    store.upsert_pkce_authorization_job(job.clone()).await?;
    assert_eq!(
        store
            .current_pkce_authorization_job(&workspace_id, &server_id)
            .await?
            .expect("pending pkce job")
            .job_id,
        job.job_id
    );

    store
        .mark_pkce_authorization_job_state(
            &job.job_id,
            McpOAuthPkceAuthorizationJobState::Expired,
            Some(
                McpPkceAuthorizationReasonCode::CallbackTimeout
                    .as_str()
                    .to_owned(),
            ),
            now + Duration::minutes(11),
        )
        .await?;

    assert!(store
        .current_pkce_authorization_job(&workspace_id, &server_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn public_authorization_and_secret_tokens_require_exact_binding() -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let binding = binding()?;
    let stale_binding =
        binding_with_digests(CHANGED_CONFIG_DIGEST.to_owned(), METADATA_DIGEST.to_owned())?;
    let authorization_store = FakeAuthorizationStore::default();
    let token_store = FakeTokenStore::default();

    authorization_store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            binding.clone(),
            McpAuthorizationState::Authorized,
            now,
            Some(now + Duration::hours(1)),
            Some("mcp.authorization.authorized".to_owned()),
        )?)
        .await?;
    token_store
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(
                "ACCESS_TOKEN_SENTINEL".to_owned(),
                Some("REFRESH_TOKEN_SENTINEL".to_owned()),
                Some(now + Duration::hours(1)),
            )?,
        )
        .await?;

    let public = authorization_store
        .current_authorization(&binding)
        .await?
        .expect("exact public authorization");
    assert_eq!(public.state, McpAuthorizationState::Authorized);
    assert_eq!(
        token_store
            .resolve_access_token(&binding)
            .await?
            .expect("access token")
            .expose_secret(),
        "ACCESS_TOKEN_SENTINEL"
    );
    assert_eq!(
        token_store
            .take_refresh_token_for_authorization(&binding)
            .await?
            .expect("refresh token")
            .expose_secret(),
        "REFRESH_TOKEN_SENTINEL"
    );

    assert!(authorization_store
        .current_authorization(&stale_binding)
        .await?
        .is_none());
    assert!(token_store
        .resolve_access_token(&stale_binding)
        .await?
        .is_none());
    assert!(token_store
        .take_refresh_token_for_authorization(&stale_binding)
        .await?
        .is_none());

    let public_debug = format!("{public:?}");
    let public_json = serde_json::to_string(&public)?;
    assert!(!public_debug.contains("ACCESS_TOKEN_SENTINEL"));
    assert!(!public_json.contains("REFRESH_TOKEN_SENTINEL"));

    Ok(())
}

#[tokio::test]
async fn public_port_records_omit_final_secret_sentinels() -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let binding = binding()?;
    let authorization_store = FakeAuthorizationStore::default();
    let token_store = FakeTokenStore::default();

    authorization_store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            binding.clone(),
            McpAuthorizationState::Failed,
            now,
            None,
            Some("mcp.authorization.redacted_failure".to_owned()),
        )?)
        .await?;
    token_store
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(
                "ACCESS_TOKEN_FINAL_SENTINEL".to_owned(),
                Some("REFRESH_TOKEN_FINAL_SENTINEL".to_owned()),
                None,
            )?,
        )
        .await?;

    let public = authorization_store
        .current_authorization(&binding)
        .await?
        .expect("public record");
    let public_rendered = format!("{public:?}{}", serde_json::to_string(&public)?);
    for sentinel in [
        "ACCESS_TOKEN_FINAL_SENTINEL",
        "REFRESH_TOKEN_FINAL_SENTINEL",
        "DEVICE_CODE_FINAL_SENTINEL",
        "USER_CODE_FINAL_SENTINEL",
        "CLIENT_SECRET_FINAL_SENTINEL",
        "RAW_ERROR_FINAL_SENTINEL",
    ] {
        assert!(!public_rendered.contains(sentinel));
    }
    assert_eq!(
        token_store
            .resolve_access_token(&binding)
            .await?
            .expect("protected token fake receives access token")
            .expose_secret(),
        "ACCESS_TOKEN_FINAL_SENTINEL"
    );

    Ok(())
}

#[test]
fn refresh_and_revoke_contracts_keep_secret_material_out_of_public_debug() -> Result<()> {
    let binding = binding()?;
    let refresh = McpOAuthRefreshRequest {
        binding: binding.clone(),
        metadata: metadata()?,
        refresh_token: McpOAuthRefreshToken::new("REFRESH_TOKEN_M3_FINAL_SENTINEL".to_owned()),
    };
    let refreshed = McpOAuthRefreshOutcome::Refreshed {
        token_material: McpOAuthTokenMaterial::new(
            "ACCESS_TOKEN_M3_FINAL_SENTINEL".to_owned(),
            Some("REFRESH_TOKEN_M3_REPLACEMENT_SENTINEL".to_owned()),
            Some(OffsetDateTime::now_utc() + Duration::hours(1)),
        )?,
    };
    let revoke = McpOAuthRevokeRequest {
        binding,
        metadata: metadata()?,
        refresh_token: McpOAuthRefreshToken::new("REFRESH_TOKEN_M3_FINAL_SENTINEL".to_owned()),
    };
    let remote_failure = McpOAuthRevokeOutcome::RemoteFailed {
        reason_code: "mcp.authorization.revoke_remote_failed".to_owned(),
    };

    let rendered = format!("{refresh:?}{refreshed:?}{revoke:?}{remote_failure:?}");
    for sentinel in [
        "ACCESS_TOKEN_M3_FINAL_SENTINEL",
        "REFRESH_TOKEN_M3_FINAL_SENTINEL",
        "REFRESH_TOKEN_M3_REPLACEMENT_SENTINEL",
        "CLIENT_SECRET_M3_FINAL_SENTINEL",
        "RAW_BODY_M3_FINAL_SENTINEL",
    ] {
        assert!(!rendered.contains(sentinel));
    }
    assert_eq!(
        remote_failure.reason_code(),
        "mcp.authorization.revoke_remote_failed"
    );
    Ok(())
}
