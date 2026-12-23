use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_app::{
    http_mcp_trust_policy_for_test, McpOperatorConfigCatalogInput, McpOperatorConfigInput,
    McpOperatorOAuthRegistrationSummary, McpPkceCallbackInput, RuntimeBuilder,
};
use zen_agent_domain::{
    McpAuthorizationState, McpOAuthAuthorizationRecord, McpOAuthDeviceAuthorizationJob,
    McpOAuthDeviceAuthorizationJobId, McpOAuthDeviceAuthorizationJobState, McpOAuthMetadata,
    McpOAuthMetadataInput, McpOAuthPkceAuthorizationJob, McpOAuthPkceAuthorizationJobId,
    McpOAuthPkceAuthorizationJobState, McpOAuthTokenBinding, McpOAuthTokenBindingInput,
    McpOAuthTokenMaterial, McpServerId, WorkspaceId,
};
use zen_agent_ports::{
    McpAuthorizationStorePort, McpOAuthAccessToken, McpOAuthAuthorizationWorkflowPort,
    McpOAuthDeviceAuthorizationStart, McpOAuthDeviceAuthorizationStartRequest,
    McpOAuthDeviceAuthorizationStorePort, McpOAuthDevicePollOutcome, McpOAuthDevicePollRequest,
    McpOAuthMetadataDiscoveryRequest, McpOAuthMetadataQuery, McpOAuthMetadataRecord,
    McpOAuthPkceAuthorizationStorePort, McpOAuthPkceAuthorizationUrlRequest,
    McpOAuthPkceAuthorizationUrlStart, McpOAuthPkceCallback,
    McpOAuthPkceCallbackListenerFactoryPort, McpOAuthPkceCallbackSessionPort,
    McpOAuthPkceTokenExchangeOutcome, McpOAuthPkceTokenExchangeRequest, McpOAuthRefreshOutcome,
    McpOAuthRefreshRequest, McpOAuthRefreshToken, McpOAuthRevokeOutcome, McpOAuthRevokeRequest,
    McpOAuthTokenStorePort,
};

const CONFIG_DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const METADATA_DIGEST: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const DEVICE_CODE_SENTINEL: &str = "DEVICE_CODE_M2_FINAL_SENTINEL";
const USER_CODE_SENTINEL: &str = "USER_CODE_M2_FINAL_SENTINEL";
const ACCESS_TOKEN_SENTINEL: &str = "ACCESS_TOKEN_M2_FINAL_SENTINEL";
const REFRESH_TOKEN_SENTINEL: &str = "REFRESH_TOKEN_M2_FINAL_SENTINEL";
const ACCESS_TOKEN_M3_SENTINEL: &str = "ACCESS_TOKEN_M3_REFRESH_SENTINEL";
const REFRESH_TOKEN_M3_SENTINEL: &str = "REFRESH_TOKEN_M3_REFRESH_SENTINEL";
const PKCE_CODE_SENTINEL: &str = "PKCE_CODE_M3_APP_SENTINEL";
const PKCE_STATE_SENTINEL: &str = "PKCE_STATE_M3_APP_SENTINEL";
const PKCE_VERIFIER_SENTINEL: &str = "PKCE_VERIFIER_M3_APP_SENTINEL";
const PKCE_LOOPBACK_CODE_SENTINEL: &str = "PKCE_LOOPBACK_CODE_SENTINEL";
const PKCE_LOOPBACK_STATE_SENTINEL: &str = "PKCE_LOOPBACK_STATE_SENTINEL";
const PKCE_LOOPBACK_VERIFIER_SENTINEL: &str = "PKCE_LOOPBACK_VERIFIER_SENTINEL";
const PKCE_LOOPBACK_RAW_QUERY_SENTINEL: &str = "code=PKCE_LOOPBACK_CODE_SENTINEL";

#[tokio::test]
async fn device_authorization_start_dedupes_and_redacts_public_status() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000741",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        public_store.clone(),
        auth_store,
        token_store,
        Some(oauth_operator_config()),
    )
    .await?;

    let started = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    assert_eq!(started.user_code.as_deref(), Some(USER_CODE_SENTINEL));
    assert_eq!(workflow.start_count(), 1);

    let status = app
        .mcp_authorization()
        .mcp_authorization_status_for_operator("docs_http")
        .await?;
    assert_eq!(
        status.authorization_state,
        Some(McpAuthorizationState::DevicePending)
    );
    assert_eq!(status.redaction_marker, "REDACTED");
    let rendered = format!("{status:?}");
    assert!(!rendered.contains(USER_CODE_SENTINEL));
    assert!(!rendered.contains(DEVICE_CODE_SENTINEL));

    let repeated = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    assert_eq!(repeated.user_code, None);
    assert_eq!(workflow.start_count(), 1);
    Ok(())
}

#[tokio::test]
async fn device_authorization_gates_trust_and_missing_registration_before_network() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let app = test_app(
        None,
        workflow.clone(),
        Arc::new(FakePublicOAuthStore::default()),
        Arc::new(FakeAuthorizationStore::default()),
        Arc::new(FakeTokenStore::default()),
        Some(oauth_operator_config()),
    )
    .await?;
    let err = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await
        .expect_err("trust must block before network");
    assert!(err.to_string().contains("mcp.trust.missing_policy"));
    assert_eq!(workflow.metadata_count(), 0);

    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000742",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        Arc::new(FakePublicOAuthStore::default()),
        Arc::new(FakeAuthorizationStore::default()),
        Arc::new(FakeTokenStore::default()),
        Some(non_oauth_operator_config()),
    )
    .await?;
    let err = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await
        .expect_err("missing registration must block before network");
    assert!(err
        .to_string()
        .contains("mcp.authorization.metadata_invalid"));
    assert_eq!(workflow.metadata_count(), 0);
    Ok(())
}

#[tokio::test]
async fn pkce_required_policy_rejects_device_authorization_entrypoint_before_network() -> Result<()>
{
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000742",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        Arc::new(FakePublicOAuthStore::default()),
        Arc::new(FakeAuthorizationStore::default()),
        Arc::new(FakeTokenStore::default()),
        Some(pkce_oauth_operator_config()),
    )
    .await?;

    let err = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await
        .expect_err("pkce policy must require explicit pkce authorization");

    assert!(err.to_string().contains("mcp.authorization.pkce_required"));
    assert_eq!(workflow.metadata_count(), 0);
    assert_eq!(workflow.start_count(), 0);
    Ok(())
}

#[tokio::test]
async fn device_authorization_poll_updates_state_and_writes_successful_tokens() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000743",
            "mcp.docs_http",
        )?),
        workflow,
        public_store.clone(),
        auth_store.clone(),
        token_store.clone(),
        Some(oauth_operator_config()),
    )
    .await?;
    let started = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;

    let pending = app
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(started.job_id.clone())
        .await?;
    assert_eq!(pending.state, McpOAuthDeviceAuthorizationJobState::Pending);

    let slow = app
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(started.job_id.clone())
        .await?;
    assert_eq!(slow.state, McpOAuthDeviceAuthorizationJobState::SlowDown);

    let authorized = app
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(started.job_id)
        .await?;
    assert_eq!(
        authorized.state,
        McpOAuthDeviceAuthorizationJobState::Authorized
    );

    assert_eq!(
        token_store
            .latest_access_token()
            .expect("stored token")
            .expose_secret(),
        ACCESS_TOKEN_SENTINEL
    );
    assert_eq!(
        token_store
            .latest_refresh_token()
            .expect("stored refresh token")
            .expose_secret(),
        REFRESH_TOKEN_SENTINEL
    );
    assert_eq!(
        auth_store.latest_state().expect("stored authorization"),
        McpAuthorizationState::Authorized
    );
    assert!(!public_store.rendered().contains(ACCESS_TOKEN_SENTINEL));
    assert!(!auth_store.rendered().contains(REFRESH_TOKEN_SENTINEL));
    Ok(())
}

#[tokio::test]
async fn oauth_operator_list_and_inspect_do_not_call_provider() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000744",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        Arc::new(FakePublicOAuthStore::default()),
        Arc::new(FakeAuthorizationStore::default()),
        Arc::new(FakeTokenStore::default()),
        Some(oauth_operator_config()),
    )
    .await?;

    let listed = app.extensions().list_mcp_servers_for_operator().await?;
    assert_eq!(listed.len(), 1);
    let inspected = app
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(inspected.server_id, "docs_http");
    assert_eq!(workflow.metadata_count(), 0);
    assert_eq!(workflow.start_count(), 0);
    assert_eq!(workflow.poll_count(), 0);
    Ok(())
}

#[tokio::test]
async fn revoke_persists_local_revocation_before_remote_best_effort() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000745",
            "mcp.docs_http",
        )?),
        workflow,
        public_store,
        auth_store.clone(),
        Arc::new(FakeTokenStore::default()),
        Some(oauth_operator_config()),
    )
    .await?;
    app.mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;

    let revoked = app
        .mcp_authorization()
        .revoke_mcp_authorization_for_operator("docs_http")
        .await?;
    assert_eq!(revoked.state, McpAuthorizationState::Revoked);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Revoked)
    );
    Ok(())
}

#[tokio::test]
async fn revoke_keeps_local_access_removed_when_remote_revoke_fails() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    workflow.set_revoke_failure();
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000749",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        public_store,
        auth_store.clone(),
        token_store.clone(),
        Some(oauth_operator_config()),
    )
    .await?;
    let started = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    for _ in 0..3 {
        app.mcp_authorization()
            .poll_mcp_authorization_for_operator(started.job_id.clone())
            .await?;
    }

    let revoked = app
        .mcp_authorization()
        .revoke_mcp_authorization_for_operator("docs_http")
        .await?;

    assert_eq!(revoked.state, McpAuthorizationState::Revoked);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Revoked)
    );
    assert!(token_store.latest_access_token().is_none());
    assert!(token_store.latest_refresh_token().is_none());
    assert_eq!(workflow.revoke_count(), 1);
    Ok(())
}

#[tokio::test]
async fn refresh_without_protected_token_expires_local_authorization() -> Result<()> {
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000746",
            "mcp.docs_http",
        )?),
        Arc::new(FakeOAuthWorkflow::default()),
        Arc::new(FakePublicOAuthStore::default()),
        Arc::new(FakeAuthorizationStore::default()),
        Arc::new(FakeTokenStore::default()),
        Some(oauth_operator_config()),
    )
    .await?;
    app.mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let result = app
        .mcp_authorization()
        .refresh_mcp_authorization_for_operator("docs_http")
        .await?;
    assert_eq!(result.state, McpAuthorizationState::Expired);
    assert_eq!(result.reason_code, "mcp.authorization.refresh_failed");
    Ok(())
}

#[tokio::test]
async fn authorization_status_prefers_persisted_expired_state_without_provider_call() -> Result<()>
{
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000748",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        Arc::new(FakePublicOAuthStore::default()),
        Arc::new(FakeAuthorizationStore::default()),
        Arc::new(FakeTokenStore::default()),
        Some(oauth_operator_config()),
    )
    .await?;
    app.mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    app.mcp_authorization()
        .refresh_mcp_authorization_for_operator("docs_http")
        .await?;

    let status = app
        .mcp_authorization()
        .mcp_authorization_status_for_operator("docs_http")
        .await?;

    assert_eq!(
        status.authorization_state,
        Some(McpAuthorizationState::Expired)
    );
    assert_eq!(status.reason_code, "mcp.authorization.refresh_failed");
    assert_eq!(workflow.metadata_count(), 1);
    assert_eq!(workflow.start_count(), 1);
    assert_eq!(workflow.poll_count(), 0);
    Ok(())
}

#[tokio::test]
async fn refresh_replaces_protected_tokens_and_keeps_authorization() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    workflow.set_refresh_outcome(McpOAuthRefreshOutcome::Refreshed {
        token_material: McpOAuthTokenMaterial::new(
            ACCESS_TOKEN_M3_SENTINEL.to_owned(),
            Some(REFRESH_TOKEN_M3_SENTINEL.to_owned()),
            None,
        )?,
    });
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000747",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        public_store,
        auth_store.clone(),
        token_store.clone(),
        Some(oauth_operator_config()),
    )
    .await?;
    let started = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    for _ in 0..3 {
        app.mcp_authorization()
            .poll_mcp_authorization_for_operator(started.job_id.clone())
            .await?;
    }

    let refreshed = app
        .mcp_authorization()
        .refresh_mcp_authorization_for_operator("docs_http")
        .await?;

    assert_eq!(refreshed.state, McpAuthorizationState::Authorized);
    assert_eq!(
        token_store
            .latest_access_token()
            .expect("replacement access token")
            .expose_secret(),
        ACCESS_TOKEN_M3_SENTINEL
    );
    assert_eq!(
        token_store
            .latest_refresh_token()
            .expect("replacement refresh token")
            .expose_secret(),
        REFRESH_TOKEN_M3_SENTINEL
    );
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Authorized)
    );
    assert_eq!(workflow.refresh_count(), 1);
    Ok(())
}

#[tokio::test]
async fn revoked_pending_device_job_cannot_reauthorize_by_polling() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let tokens = Arc::new(FakeTokenStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000741",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        Arc::new(FakePublicOAuthStore::default()),
        Arc::new(FakeAuthorizationStore::default()),
        tokens.clone(),
        Some(oauth_operator_config()),
    )
    .await?;
    let pending = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    app.mcp_authorization()
        .revoke_mcp_authorization_for_operator("docs_http")
        .await?;
    assert!(app
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(pending.job_id)
        .await
        .is_err());
    assert_eq!(workflow.poll_count(), 0);
    assert!(tokens.latest_access_token().is_none());
    Ok(())
}

#[tokio::test]
async fn transient_refresh_failure_preserves_tokens_and_invalid_grant_revokes() -> Result<()> {
    for reason in [
        "mcp.authorization.refresh_retryable",
        "mcp.authorization.invalid_grant",
    ] {
        let workflow = Arc::new(FakeOAuthWorkflow::default());
        let tokens = Arc::new(FakeTokenStore::default());
        let auth = Arc::new(FakeAuthorizationStore::default());
        let app = test_app(
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000741",
                "mcp.docs_http",
            )?),
            workflow.clone(),
            Arc::new(FakePublicOAuthStore::default()),
            auth.clone(),
            tokens.clone(),
            Some(oauth_operator_config()),
        )
        .await?;
        let started = app
            .mcp_authorization()
            .authorize_mcp_server_for_operator("docs_http")
            .await?;
        for _ in 0..3 {
            app.mcp_authorization()
                .poll_mcp_authorization_for_operator(started.job_id.clone())
                .await?;
        }
        workflow.set_refresh_outcome(McpOAuthRefreshOutcome::Failed {
            reason_code: reason.into(),
        });
        let refreshed = app
            .mcp_authorization()
            .refresh_mcp_authorization_for_operator("docs_http")
            .await?;
        if reason.ends_with("invalid_grant") {
            assert!(tokens.latest_access_token().is_none());
            assert_eq!(refreshed.state, McpAuthorizationState::Revoked);
        } else {
            assert!(tokens.latest_refresh_token().is_some());
            assert_eq!(refreshed.state, McpAuthorizationState::RefreshRequired);
        }
    }
    Ok(())
}

#[tokio::test]
async fn real_expiry_is_persisted_and_concurrent_preflight_refreshes_once() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let expiry = OffsetDateTime::now_utc() + Duration::minutes(2);
    *workflow.issued_expiry.lock().unwrap() = Some(expiry);
    workflow.set_refresh_outcome(McpOAuthRefreshOutcome::Refreshed {
        token_material: McpOAuthTokenMaterial::new(
            "fresh".into(),
            Some("refresh".into()),
            Some(OffsetDateTime::now_utc() + Duration::hours(1)),
        )?,
    });
    let auth = Arc::new(FakeAuthorizationStore::default());
    let tokens = Arc::new(FakeTokenStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000741",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        Arc::new(FakePublicOAuthStore::default()),
        auth.clone(),
        tokens.clone(),
        Some(oauth_operator_config()),
    )
    .await?;
    let started = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    for _ in 0..3 {
        app.mcp_authorization()
            .poll_mcp_authorization_for_operator(started.job_id.clone())
            .await?;
    }
    assert_eq!(
        auth.records.lock().unwrap().last().unwrap().expires_at,
        Some(expiry)
    );
    {
        let mut records = auth.records.lock().unwrap();
        let record = records.last_mut().unwrap();
        record.expires_at = Some(OffsetDateTime::now_utc() - Duration::seconds(1));
        record.updated_at = OffsetDateTime::now_utc() - Duration::hours(1);
    }
    assert_eq!(
        app.mcp_authorization()
            .mcp_authorization_status_for_operator("docs_http")
            .await?
            .authorization_state,
        Some(McpAuthorizationState::RefreshRequired)
    );
    let service = app.mcp_authorization();
    let (first, second) = tokio::join!(
        service.refresh_mcp_authorization_before_request_for_operator("docs_http"),
        service.refresh_mcp_authorization_before_request_for_operator("docs_http")
    );
    first?;
    second?;
    assert_eq!(workflow.refresh_count(), 1);
    tokens.tokens.lock().unwrap().clear();
    assert_eq!(
        service
            .mcp_authorization_status_for_operator("docs_http")
            .await?
            .authorization_state,
        Some(McpAuthorizationState::AuthorizationRequired)
    );
    Ok(())
}

#[tokio::test]
async fn restart_lost_device_context_invalidates_job_and_starts_new_authorization() -> Result<()> {
    let public = Arc::new(FakePublicOAuthStore::default());
    let auth = Arc::new(FakeAuthorizationStore::default());
    let tokens = Arc::new(FakeTokenStore::default());
    let policy =
        http_mcp_trust_policy_for_test("00000000-0000-0000-0000-000000000741", "mcp.docs_http")?;
    let app = test_app(
        Some(policy.clone()),
        Arc::new(FakeOAuthWorkflow::default()),
        public.clone(),
        auth.clone(),
        tokens.clone(),
        Some(oauth_operator_config()),
    )
    .await?;
    let old = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let restarted = test_app(
        Some(policy),
        Arc::new(FakeOAuthWorkflow::default()),
        public.clone(),
        auth,
        tokens,
        Some(oauth_operator_config()),
    )
    .await?;
    let new = restarted
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    assert_ne!(old.job_id, new.job_id);
    assert_eq!(
        public
            .jobs
            .lock()
            .unwrap()
            .iter()
            .find(|job| job.job_id == old.job_id)
            .unwrap()
            .state,
        McpOAuthDeviceAuthorizationJobState::Expired
    );
    Ok(())
}

#[tokio::test]
async fn pending_authorization_from_old_configuration_is_not_reported_as_current() -> Result<()> {
    let public = Arc::new(FakePublicOAuthStore::default());
    let auth = Arc::new(FakeAuthorizationStore::default());
    let tokens = Arc::new(FakeTokenStore::default());
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let policy =
        http_mcp_trust_policy_for_test("00000000-0000-0000-0000-000000000741", "mcp.docs_http")?;
    let app = test_app(
        Some(policy.clone()),
        workflow.clone(),
        public.clone(),
        auth.clone(),
        tokens.clone(),
        Some(oauth_operator_config()),
    )
    .await?;
    app.mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let mut changed = oauth_operator_config();
    changed.endpoint_url = Some("https://changed.example/rpc".into());
    let changed_app = test_app(
        Some(policy),
        workflow.clone(),
        public,
        auth,
        tokens,
        Some(changed),
    )
    .await?;
    let status = changed_app
        .mcp_authorization()
        .mcp_authorization_status_for_operator("docs_http")
        .await?;
    assert_eq!(
        status.authorization_state,
        Some(McpAuthorizationState::AuthorizationRequired)
    );
    assert_eq!(workflow.start_count(), 1);
    Ok(())
}

#[tokio::test]
async fn request_preflight_refreshes_once_when_authorization_requires_refresh() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    workflow.set_refresh_outcome(McpOAuthRefreshOutcome::Refreshed {
        token_material: McpOAuthTokenMaterial::new(
            ACCESS_TOKEN_M3_SENTINEL.to_owned(),
            Some(REFRESH_TOKEN_M3_SENTINEL.to_owned()),
            None,
        )?,
    });
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000750",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        Arc::new(FakePublicOAuthStore::default()),
        auth_store.clone(),
        token_store.clone(),
        Some(oauth_operator_config()),
    )
    .await?;
    let started = app
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    for _ in 0..3 {
        app.mcp_authorization()
            .poll_mcp_authorization_for_operator(started.job_id.clone())
            .await?;
    }
    auth_store.mark_latest_for_test(
        McpAuthorizationState::RefreshRequired,
        Some("mcp.authorization.refresh_required".to_owned()),
    );

    let preflight = app
        .mcp_authorization()
        .refresh_mcp_authorization_before_request_for_operator("docs_http")
        .await?;

    assert_eq!(
        preflight.expect("refreshed").state,
        McpAuthorizationState::Authorized
    );
    assert_eq!(workflow.refresh_count(), 1);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Authorized)
    );
    assert_eq!(
        token_store
            .latest_access_token()
            .expect("access")
            .expose_secret(),
        ACCESS_TOKEN_M3_SENTINEL
    );
    Ok(())
}

#[tokio::test]
async fn pkce_authorization_start_creates_redacted_loopback_job() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000755",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        public_store.clone(),
        Arc::new(FakeAuthorizationStore::default()),
        Arc::new(FakeTokenStore::default()),
        Some(pkce_oauth_operator_config()),
    )
    .await?;

    let started = app
        .mcp_authorization()
        .authorize_mcp_server_with_pkce_for_operator("docs_http")
        .await?;

    assert_eq!(started.grant_type.as_str(), "authorization_code_pkce");
    assert!(started.authorization_url.contains("response_type=code"));
    assert!(started.redirect_uri.starts_with("http://127.0.0.1:"));
    assert_eq!(started.redaction_marker, "REDACTED");
    assert_eq!(workflow.metadata_count(), 1);
    assert_eq!(workflow.pkce_start_count(), 1);
    let status = app
        .mcp_authorization()
        .mcp_authorization_status_for_operator("docs_http")
        .await?;
    assert_eq!(
        status.grant_type.as_deref(),
        Some("authorization_code_pkce")
    );
    assert_eq!(
        status.pkce_job.as_ref().expect("pkce job").state,
        McpOAuthPkceAuthorizationJobState::Pending
    );
    assert!(status
        .binding_digest
        .as_deref()
        .unwrap_or_default()
        .starts_with("sha256:"));
    let rendered = format!("{started:?}{}", public_store.rendered());
    for sentinel in [
        PKCE_CODE_SENTINEL,
        PKCE_STATE_SENTINEL,
        PKCE_VERIFIER_SENTINEL,
        ACCESS_TOKEN_SENTINEL,
        REFRESH_TOKEN_SENTINEL,
    ] {
        assert!(!rendered.contains(sentinel));
    }
    Ok(())
}

#[tokio::test]
async fn pkce_loopback_start_uses_injected_random_callback_listener() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let callback_factory = Arc::new(FakePkceCallbackFactory::new(
        "http://127.0.0.1:51234/callback",
        "127.0.0.1:51234",
        McpOAuthPkceCallback {
            authorization_code: PKCE_LOOPBACK_CODE_SENTINEL.to_owned(),
            state: PKCE_LOOPBACK_STATE_SENTINEL.to_owned(),
        },
    ));
    let app = test_app_with_callback_factory(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000758",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        public_store.clone(),
        Arc::new(FakeAuthorizationStore::default()),
        Arc::new(FakeTokenStore::default()),
        Some(pkce_oauth_operator_config()),
        Some(callback_factory),
    )
    .await?;

    let started = app
        .mcp_authorization()
        .authorize_mcp_server_with_pkce_for_operator("docs_http")
        .await?;

    assert_eq!(started.redirect_uri, "http://127.0.0.1:51234/callback");
    assert_eq!(started.callback_address, "127.0.0.1:51234");
    assert!(!started.redirect_uri.contains("49152"));
    assert_eq!(
        workflow.latest_pkce_redirect_uri().as_deref(),
        Some("http://127.0.0.1:51234/callback")
    );
    let job = public_store.latest_pkce_job().expect("pkce job");
    assert_eq!(job.redirect_uri, "http://127.0.0.1:51234/callback");
    assert_eq!(job.callback_address, "127.0.0.1:51234");
    assert!(job.state_digest.starts_with("sha256:") || job.state_digest.len() == 64);
    let rendered = format!("{started:?}{}", public_store.rendered());
    for sentinel in [
        PKCE_LOOPBACK_CODE_SENTINEL,
        PKCE_LOOPBACK_STATE_SENTINEL,
        PKCE_LOOPBACK_VERIFIER_SENTINEL,
        PKCE_LOOPBACK_RAW_QUERY_SENTINEL,
        PKCE_VERIFIER_SENTINEL,
    ] {
        assert!(!rendered.contains(sentinel));
    }
    Ok(())
}

#[tokio::test]
async fn pkce_loopback_callback_can_be_waited_and_completed_once() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let callback_factory = Arc::new(FakePkceCallbackFactory::new(
        "http://127.0.0.1:51235/callback",
        "127.0.0.1:51235",
        McpOAuthPkceCallback {
            authorization_code: PKCE_LOOPBACK_CODE_SENTINEL.to_owned(),
            state: PKCE_LOOPBACK_STATE_SENTINEL.to_owned(),
        },
    ));
    let app = test_app_with_callback_factory(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000759",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        public_store.clone(),
        auth_store.clone(),
        token_store.clone(),
        Some(pkce_oauth_operator_config()),
        Some(callback_factory.clone()),
    )
    .await?;

    let started = app
        .mcp_authorization()
        .authorize_mcp_server_with_pkce_for_operator("docs_http")
        .await?;
    callback_factory.set_callback(McpOAuthPkceCallback {
        authorization_code: PKCE_LOOPBACK_CODE_SENTINEL.to_owned(),
        state: workflow.latest_pkce_state().expect("pkce state"),
    });
    let completed = app
        .mcp_authorization()
        .wait_for_mcp_pkce_callback_for_operator(
            started.job_id.clone(),
            std::time::Duration::from_millis(50),
        )
        .await?;

    assert_eq!(completed.state, McpAuthorizationState::Authorized);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Authorized)
    );
    assert_eq!(
        token_store
            .latest_access_token()
            .expect("access")
            .expose_secret(),
        ACCESS_TOKEN_SENTINEL
    );
    assert_eq!(
        public_store.latest_pkce_state(),
        Some(McpOAuthPkceAuthorizationJobState::Authorized)
    );
    let replay = app
        .mcp_authorization()
        .wait_for_mcp_pkce_callback_for_operator(
            started.job_id,
            std::time::Duration::from_millis(50),
        )
        .await
        .expect_err("callback session can only be consumed once");
    assert!(replay
        .to_string()
        .contains("mcp.authorization.job_replayed"));
    let rendered = format!(
        "{completed:?}{}{}",
        public_store.rendered(),
        auth_store.rendered()
    );
    for sentinel in [
        PKCE_LOOPBACK_CODE_SENTINEL,
        PKCE_LOOPBACK_STATE_SENTINEL,
        PKCE_LOOPBACK_VERIFIER_SENTINEL,
        PKCE_LOOPBACK_RAW_QUERY_SENTINEL,
        ACCESS_TOKEN_SENTINEL,
        REFRESH_TOKEN_SENTINEL,
    ] {
        assert!(!rendered.contains(sentinel));
    }
    Ok(())
}

#[tokio::test]
async fn pkce_callback_success_writes_tokens_and_marks_authorized() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000756",
            "mcp.docs_http",
        )?),
        workflow.clone(),
        public_store.clone(),
        auth_store.clone(),
        token_store.clone(),
        Some(pkce_oauth_operator_config()),
    )
    .await?;

    let started = app
        .mcp_authorization()
        .authorize_mcp_server_with_pkce_for_operator("docs_http")
        .await?;
    let state = workflow.latest_pkce_state().expect("pkce state");
    let completed = app
        .mcp_authorization()
        .complete_mcp_pkce_authorization_for_operator(
            started.job_id,
            McpPkceCallbackInput {
                authorization_code: PKCE_CODE_SENTINEL.to_owned(),
                state,
                redirect_uri: started.redirect_uri,
            },
        )
        .await?;

    assert_eq!(completed.state, McpAuthorizationState::Authorized);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Authorized)
    );
    assert_eq!(
        token_store
            .latest_access_token()
            .expect("access")
            .expose_secret(),
        ACCESS_TOKEN_SENTINEL
    );
    assert_eq!(
        public_store.latest_pkce_state(),
        Some(McpOAuthPkceAuthorizationJobState::Authorized)
    );
    assert_eq!(workflow.pkce_exchange_count(), 1);
    Ok(())
}

#[tokio::test]
async fn pkce_callback_rejects_state_mismatch_and_replayed_job() -> Result<()> {
    let workflow = Arc::new(FakeOAuthWorkflow::default());
    let app = test_app(
        Some(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000757",
            "mcp.docs_http",
        )?),
        workflow,
        Arc::new(FakePublicOAuthStore::default()),
        Arc::new(FakeAuthorizationStore::default()),
        Arc::new(FakeTokenStore::default()),
        Some(pkce_oauth_operator_config()),
    )
    .await?;
    let started = app
        .mcp_authorization()
        .authorize_mcp_server_with_pkce_for_operator("docs_http")
        .await?;
    let job_id = started.job_id.clone();

    let err = app
        .mcp_authorization()
        .complete_mcp_pkce_authorization_for_operator(
            started.job_id,
            McpPkceCallbackInput {
                authorization_code: PKCE_CODE_SENTINEL.to_owned(),
                state: "wrong-state".to_owned(),
                redirect_uri: started.redirect_uri.clone(),
            },
        )
        .await
        .expect_err("wrong state must fail");
    assert!(err.to_string().contains("mcp.authorization.state_mismatch"));

    let replay = app
        .mcp_authorization()
        .complete_mcp_pkce_authorization_for_operator(
            job_id,
            McpPkceCallbackInput {
                authorization_code: PKCE_CODE_SENTINEL.to_owned(),
                state: PKCE_STATE_SENTINEL.to_owned(),
                redirect_uri: started.redirect_uri,
            },
        )
        .await
        .expect_err("consumed job secret must replay-fail");
    assert!(replay
        .to_string()
        .contains("mcp.authorization.job_replayed"));
    Ok(())
}

async fn test_app(
    trust_policy: Option<zen_agent_domain::ExternalSourceTrustPolicy>,
    workflow: Arc<FakeOAuthWorkflow>,
    public_store: Arc<FakePublicOAuthStore>,
    auth_store: Arc<FakeAuthorizationStore>,
    token_store: Arc<FakeTokenStore>,
    config: Option<McpOperatorConfigInput>,
) -> Result<zen_agent_app::ZenAgentApp> {
    test_app_with_callback_factory(
        trust_policy,
        workflow,
        public_store,
        auth_store,
        token_store,
        config,
        None,
    )
    .await
}

async fn test_app_with_callback_factory(
    trust_policy: Option<zen_agent_domain::ExternalSourceTrustPolicy>,
    workflow: Arc<FakeOAuthWorkflow>,
    public_store: Arc<FakePublicOAuthStore>,
    auth_store: Arc<FakeAuthorizationStore>,
    token_store: Arc<FakeTokenStore>,
    config: Option<McpOperatorConfigInput>,
    callback_factory: Option<Arc<dyn McpOAuthPkceCallbackListenerFactoryPort>>,
) -> Result<zen_agent_app::ZenAgentApp> {
    let mut builder = RuntimeBuilder::sqlite_defaults()
        .with_database_url(temp_sqlite_database_url("mcp-authorization-workflow"))
        .with_workspace_root(unique_workspace("mcp-authorization-workflow"))
        .with_mcp_oauth_authorization_workflow(workflow)
        .with_mcp_oauth_device_authorization_store(public_store.clone())
        .with_mcp_oauth_pkce_authorization_store(public_store)
        .with_mcp_authorization_store(auth_store)
        .with_mcp_oauth_token_store(token_store)
        .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
            configs: config.into_iter().collect(),
            errors: vec![],
        });
    if let Some(callback_factory) = callback_factory {
        builder = builder.with_mcp_oauth_pkce_callback_listener_factory(callback_factory);
    }
    if let Some(policy) = trust_policy {
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(
            &temp_sqlite_database_url("mcp-authorization-trust"),
        )
        .await?;
        zen_agent_ports::ExternalSourceTrustPolicyStorePort::upsert_trust_policy(&store, policy)
            .await?;
        builder = builder.with_external_source_trust_policy_store(Arc::new(store));
    }
    builder.build().await
}

#[derive(Clone)]
struct FakePkceCallbackFactory {
    redirect_uri: String,
    callback_address: String,
    callback: Arc<Mutex<Option<McpOAuthPkceCallback>>>,
}

impl FakePkceCallbackFactory {
    fn new(
        redirect_uri: impl Into<String>,
        callback_address: impl Into<String>,
        callback: McpOAuthPkceCallback,
    ) -> Self {
        Self {
            redirect_uri: redirect_uri.into(),
            callback_address: callback_address.into(),
            callback: Arc::new(Mutex::new(Some(callback))),
        }
    }

    fn set_callback(&self, callback: McpOAuthPkceCallback) {
        *self.callback.lock().expect("callback lock") = Some(callback);
    }
}

#[async_trait]
impl McpOAuthPkceCallbackListenerFactoryPort for FakePkceCallbackFactory {
    async fn bind_random_loopback(&self) -> Result<Arc<dyn McpOAuthPkceCallbackSessionPort>> {
        Ok(Arc::new(FakePkceCallbackSession {
            redirect_uri: self.redirect_uri.clone(),
            callback_address: self.callback_address.clone(),
            callback: self.callback.clone(),
        }))
    }
}

struct FakePkceCallbackSession {
    redirect_uri: String,
    callback_address: String,
    callback: Arc<Mutex<Option<McpOAuthPkceCallback>>>,
}

#[async_trait]
impl McpOAuthPkceCallbackSessionPort for FakePkceCallbackSession {
    fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    fn callback_address(&self) -> &str {
        &self.callback_address
    }

    async fn wait_for_callback(
        &self,
        _timeout: std::time::Duration,
    ) -> Result<McpOAuthPkceCallback> {
        self.callback
            .lock()
            .expect("callback lock")
            .take()
            .ok_or_else(|| anyhow::anyhow!("mcp.authorization.job_replayed"))
    }
}

#[derive(Default)]
struct FakeOAuthWorkflow {
    jobs: Mutex<Vec<McpOAuthDeviceAuthorizationJob>>,
    issued_expiry: Mutex<Option<OffsetDateTime>>,
    metadata_calls: Mutex<u32>,
    start_calls: Mutex<u32>,
    poll_calls: Mutex<u32>,
    refresh_calls: Mutex<u32>,
    refresh_outcome: Mutex<Option<McpOAuthRefreshOutcome>>,
    revoke_calls: Mutex<u32>,
    revoke_fails: Mutex<bool>,
    pkce_start_calls: Mutex<u32>,
    pkce_exchange_calls: Mutex<u32>,
    latest_pkce_state: Mutex<Option<String>>,
    latest_pkce_redirect_uri: Mutex<Option<String>>,
}

impl FakeOAuthWorkflow {
    fn metadata_count(&self) -> u32 {
        *self.metadata_calls.lock().expect("metadata lock")
    }

    fn start_count(&self) -> u32 {
        *self.start_calls.lock().expect("start lock")
    }

    fn poll_count(&self) -> u32 {
        *self.poll_calls.lock().expect("poll lock")
    }

    fn refresh_count(&self) -> u32 {
        *self.refresh_calls.lock().expect("refresh lock")
    }

    fn set_refresh_outcome(&self, outcome: McpOAuthRefreshOutcome) {
        *self.refresh_outcome.lock().expect("refresh outcome lock") = Some(outcome);
    }

    fn revoke_count(&self) -> u32 {
        *self.revoke_calls.lock().expect("revoke lock")
    }

    fn set_revoke_failure(&self) {
        *self.revoke_fails.lock().expect("revoke failure lock") = true;
    }

    fn pkce_start_count(&self) -> u32 {
        *self.pkce_start_calls.lock().expect("pkce start lock")
    }

    fn pkce_exchange_count(&self) -> u32 {
        *self.pkce_exchange_calls.lock().expect("pkce exchange lock")
    }

    fn latest_pkce_state(&self) -> Option<String> {
        self.latest_pkce_state
            .lock()
            .expect("pkce state lock")
            .clone()
    }

    fn latest_pkce_redirect_uri(&self) -> Option<String> {
        self.latest_pkce_redirect_uri
            .lock()
            .expect("pkce redirect lock")
            .clone()
    }
}

#[async_trait]
impl McpOAuthAuthorizationWorkflowPort for FakeOAuthWorkflow {
    async fn discover_metadata(
        &self,
        _request: McpOAuthMetadataDiscoveryRequest,
    ) -> Result<McpOAuthMetadata> {
        *self.metadata_calls.lock().expect("metadata lock") += 1;
        metadata()
    }

    async fn start_device_authorization(
        &self,
        request: McpOAuthDeviceAuthorizationStartRequest,
    ) -> Result<McpOAuthDeviceAuthorizationStart> {
        *self.start_calls.lock().expect("start lock") += 1;
        let now = OffsetDateTime::now_utc();
        let job = McpOAuthDeviceAuthorizationJob::new_pending(
            McpOAuthDeviceAuthorizationJobId::new(Uuid::new_v4().to_string())?,
            request.workspace_id,
            request.server_id,
            request.binding,
            "https://issuer.example/verify".to_owned(),
            now + Duration::minutes(10),
            5,
            Some("mcp.authorization.device_pending".to_owned()),
            now,
        )?;
        Ok(McpOAuthDeviceAuthorizationStart {
            job: {
                self.jobs.lock().unwrap().push(job.clone());
                job
            },
            verification_uri: "https://issuer.example/verify".to_owned(),
            user_code: USER_CODE_SENTINEL.to_owned(),
            poll_interval_secs: 5,
        })
    }

    async fn poll_device_authorization(
        &self,
        request: McpOAuthDevicePollRequest,
    ) -> Result<McpOAuthDevicePollOutcome> {
        let mut calls = self.poll_calls.lock().expect("poll lock");
        *calls += 1;
        let now = OffsetDateTime::now_utc();
        let job = McpOAuthDeviceAuthorizationJob::new_pending(
            request.job_id,
            WorkspaceId("default".to_owned()),
            McpServerId::new("docs_http")?,
            sample_binding()?,
            "https://issuer.example/verify".to_owned(),
            now + Duration::minutes(10),
            5,
            None,
            now,
        )?;
        Ok(match *calls {
            1 => McpOAuthDevicePollOutcome::Pending { job },
            2 => McpOAuthDevicePollOutcome::SlowDown {
                job,
                poll_interval_secs: 10,
            },
            _ => McpOAuthDevicePollOutcome::Authorized {
                job,
                token_material: McpOAuthTokenMaterial::new(
                    ACCESS_TOKEN_SENTINEL.to_owned(),
                    Some(REFRESH_TOKEN_SENTINEL.to_owned()),
                    *self.issued_expiry.lock().unwrap(),
                )?,
            },
        })
    }

    async fn authorization_job_status(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        Ok(self
            .jobs
            .lock()
            .unwrap()
            .iter()
            .find(|job| &job.job_id == job_id)
            .cloned())
    }

    async fn start_pkce_authorization(
        &self,
        request: McpOAuthPkceAuthorizationUrlRequest,
    ) -> Result<McpOAuthPkceAuthorizationUrlStart> {
        *self.pkce_start_calls.lock().expect("pkce start lock") += 1;
        *self.latest_pkce_state.lock().expect("pkce state lock") = Some(request.state.clone());
        *self
            .latest_pkce_redirect_uri
            .lock()
            .expect("pkce redirect lock") = Some(request.redirect_uri.clone());
        Ok(McpOAuthPkceAuthorizationUrlStart {
            authorization_url: format!(
                "{}?response_type=code&client_id={}&state={}&code_challenge={}&code_challenge_method=S256",
                request.metadata.authorization_endpoint(),
                request.registration.client_id(),
                request.state,
                request.code_challenge,
            ),
            expires_at: OffsetDateTime::now_utc() + Duration::minutes(10),
            redaction_marker: "REDACTED".to_owned(),
        })
    }

    async fn exchange_pkce_authorization_code(
        &self,
        request: McpOAuthPkceTokenExchangeRequest,
    ) -> Result<McpOAuthPkceTokenExchangeOutcome> {
        *self.pkce_exchange_calls.lock().expect("pkce exchange lock") += 1;
        let rendered = format!("{request:?}");
        assert!(!rendered.contains(PKCE_CODE_SENTINEL));
        assert!(!rendered.contains(PKCE_VERIFIER_SENTINEL));
        Ok(McpOAuthPkceTokenExchangeOutcome::Authorized {
            token_material: McpOAuthTokenMaterial::new(
                ACCESS_TOKEN_SENTINEL.to_owned(),
                Some(REFRESH_TOKEN_SENTINEL.to_owned()),
                None,
            )?,
        })
    }

    async fn refresh_authorization(
        &self,
        _request: McpOAuthRefreshRequest,
    ) -> Result<McpOAuthRefreshOutcome> {
        *self.refresh_calls.lock().expect("refresh lock") += 1;
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        Ok(self
            .refresh_outcome
            .lock()
            .expect("refresh outcome lock")
            .clone()
            .unwrap_or(McpOAuthRefreshOutcome::Failed {
                reason_code: "mcp.authorization.refresh_failed".to_owned(),
            }))
    }

    async fn revoke_authorization(
        &self,
        _request: McpOAuthRevokeRequest,
    ) -> Result<McpOAuthRevokeOutcome> {
        *self.revoke_calls.lock().expect("revoke lock") += 1;
        if *self.revoke_fails.lock().expect("revoke failure lock") {
            return Err(anyhow::anyhow!("remote revoke failed"));
        }
        Ok(McpOAuthRevokeOutcome::NotSupported)
    }
}

#[derive(Default)]
struct FakePublicOAuthStore {
    metadata: Mutex<Vec<McpOAuthMetadataRecord>>,
    jobs: Mutex<Vec<McpOAuthDeviceAuthorizationJob>>,
    pkce_jobs: Mutex<Vec<McpOAuthPkceAuthorizationJob>>,
}

#[async_trait]
impl McpOAuthDeviceAuthorizationStorePort for FakePublicOAuthStore {
    async fn upsert_oauth_metadata(&self, record: McpOAuthMetadataRecord) -> Result<()> {
        self.metadata.lock().expect("metadata lock").push(record);
        Ok(())
    }

    async fn current_oauth_metadata(
        &self,
        _query: &McpOAuthMetadataQuery,
    ) -> Result<Option<McpOAuthMetadataRecord>> {
        Ok(self.metadata.lock().expect("metadata lock").last().cloned())
    }

    async fn current_oauth_metadata_for_server(
        &self,
        _workspace_id: &WorkspaceId,
        _server_id: &McpServerId,
        _config_digest: &str,
    ) -> Result<Option<McpOAuthMetadataRecord>> {
        Ok(self.metadata.lock().expect("metadata lock").last().cloned())
    }

    async fn upsert_device_authorization_job(
        &self,
        job: McpOAuthDeviceAuthorizationJob,
    ) -> Result<()> {
        self.jobs
            .lock()
            .expect("job lock")
            .retain(|candidate| candidate.job_id != job.job_id);
        self.jobs.lock().expect("job lock").push(job);
        Ok(())
    }

    async fn current_device_authorization_job(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &McpServerId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        Ok(self
            .jobs
            .lock()
            .expect("job lock")
            .iter()
            .rev()
            .find(|job| {
                job.workspace_id == *workspace_id
                    && job.server_id == *server_id
                    && matches!(
                        job.state,
                        McpOAuthDeviceAuthorizationJobState::Pending
                            | McpOAuthDeviceAuthorizationJobState::SlowDown
                    )
            })
            .cloned())
    }

    async fn device_authorization_job_by_id(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        Ok(self
            .jobs
            .lock()
            .expect("job lock")
            .iter()
            .find(|job| &job.job_id == job_id)
            .cloned())
    }

    async fn mark_device_authorization_job_state(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
        state: McpOAuthDeviceAuthorizationJobState,
        reason_code: Option<String>,
        poll_interval_secs: Option<u64>,
        updated_at: OffsetDateTime,
    ) -> Result<()> {
        if let Some(job) = self
            .jobs
            .lock()
            .expect("job lock")
            .iter_mut()
            .find(|job| &job.job_id == job_id)
        {
            *job = job
                .clone()
                .with_state(state, reason_code, poll_interval_secs, updated_at)?;
        }
        Ok(())
    }
}

impl FakePublicOAuthStore {
    fn rendered(&self) -> String {
        format!(
            "{:?}{:?}{:?}",
            self.metadata.lock().expect("metadata lock"),
            self.jobs.lock().expect("job lock"),
            self.pkce_jobs.lock().expect("pkce job lock"),
        )
    }

    fn latest_pkce_state(&self) -> Option<McpOAuthPkceAuthorizationJobState> {
        self.pkce_jobs
            .lock()
            .expect("pkce job lock")
            .last()
            .map(|job| job.state)
    }

    fn latest_pkce_job(&self) -> Option<McpOAuthPkceAuthorizationJob> {
        self.pkce_jobs
            .lock()
            .expect("pkce job lock")
            .last()
            .cloned()
    }
}

#[async_trait]
impl McpOAuthPkceAuthorizationStorePort for FakePublicOAuthStore {
    async fn upsert_pkce_authorization_job(&self, job: McpOAuthPkceAuthorizationJob) -> Result<()> {
        self.pkce_jobs.lock().expect("pkce job lock").push(job);
        Ok(())
    }

    async fn current_pkce_authorization_job(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &McpServerId,
    ) -> Result<Option<McpOAuthPkceAuthorizationJob>> {
        Ok(self
            .pkce_jobs
            .lock()
            .expect("pkce job lock")
            .iter()
            .rev()
            .find(|job| job.workspace_id == *workspace_id && job.server_id == *server_id)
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
            .pkce_jobs
            .lock()
            .expect("pkce job lock")
            .iter_mut()
            .find(|job| &job.job_id == job_id)
        {
            *job = job.clone().with_state(state, reason_code, updated_at);
        }
        Ok(())
    }
}

#[derive(Default)]
struct FakeAuthorizationStore {
    records: Mutex<Vec<McpOAuthAuthorizationRecord>>,
}

impl FakeAuthorizationStore {
    fn latest_state(&self) -> Option<McpAuthorizationState> {
        self.records
            .lock()
            .expect("auth lock")
            .last()
            .map(|record| record.state)
    }

    fn rendered(&self) -> String {
        format!("{:?}", self.records.lock().expect("auth lock"))
    }

    fn mark_latest_for_test(&self, state: McpAuthorizationState, reason_code: Option<String>) {
        if let Some(record) = self.records.lock().expect("auth lock").last_mut() {
            record.state = state;
            record.reason_code = reason_code;
        }
    }
}

#[async_trait]
impl McpAuthorizationStorePort for FakeAuthorizationStore {
    async fn upsert_authorization(&self, record: McpOAuthAuthorizationRecord) -> Result<()> {
        self.records.lock().expect("auth lock").push(record);
        Ok(())
    }

    async fn current_authorization(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAuthorizationRecord>> {
        Ok(self
            .records
            .lock()
            .expect("auth lock")
            .iter()
            .rev()
            .find(|record| record.binding.matches(binding))
            .cloned())
    }

    async fn mark_authorization_state(
        &self,
        _binding: &McpOAuthTokenBinding,
        _state: McpAuthorizationState,
        _reason_code: Option<String>,
        _updated_at: OffsetDateTime,
    ) -> Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct FakeTokenStore {
    tokens: Mutex<Vec<(McpOAuthTokenBinding, McpOAuthTokenMaterial)>>,
}

impl FakeTokenStore {
    fn latest_access_token(&self) -> Option<McpOAuthAccessToken> {
        self.tokens
            .lock()
            .expect("token lock")
            .last()
            .map(|(_, material)| McpOAuthAccessToken::new(material.access_token().to_owned()))
    }

    fn latest_refresh_token(&self) -> Option<McpOAuthRefreshToken> {
        self.tokens
            .lock()
            .expect("token lock")
            .last()
            .and_then(|(_, material)| material.refresh_token())
            .map(|token| McpOAuthRefreshToken::new(token.to_owned()))
    }
}

#[async_trait]
impl McpOAuthTokenStorePort for FakeTokenStore {
    async fn store_tokens(
        &self,
        binding: &McpOAuthTokenBinding,
        material: McpOAuthTokenMaterial,
    ) -> Result<()> {
        self.tokens
            .lock()
            .expect("token lock")
            .push((binding.clone(), material));
        Ok(())
    }

    async fn resolve_access_token(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAccessToken>> {
        Ok(self
            .tokens
            .lock()
            .expect("token lock")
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
            .expect("token lock")
            .iter()
            .find(|(candidate, _)| candidate.matches(binding))
            .and_then(|(_, material)| material.refresh_token())
            .map(|value| McpOAuthRefreshToken::new(value.to_owned())))
    }

    async fn delete_tokens(&self, binding: &McpOAuthTokenBinding) -> Result<()> {
        self.tokens
            .lock()
            .expect("token lock")
            .retain(|(candidate, _)| !candidate.matches(binding));
        Ok(())
    }
}

fn oauth_operator_config() -> McpOperatorConfigInput {
    let mut config = non_oauth_operator_config();
    config.oauth_registration = Some(McpOperatorOAuthRegistrationSummary {
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        resource: None,
        grant_policy: "device_authorization".to_owned(),
    });
    config
}

fn pkce_oauth_operator_config() -> McpOperatorConfigInput {
    let mut config = oauth_operator_config();
    config
        .oauth_registration
        .as_mut()
        .expect("oauth registration")
        .grant_policy = "authorization_code_pkce".to_owned();
    config
}

fn non_oauth_operator_config() -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: "docs_http".to_owned(),
        display_name: "Docs HTTP".to_owned(),
        enabled: true,
        transport: "http".to_owned(),
        command: None,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        endpoint_url: Some("https://mcp.example.test/rpc".to_owned()),
        args: vec![],
        working_dir: None,
        env_keys: vec![],
        credential_ref: None,
        header_ref_names: vec![],
        credential_env_keys: vec![],
        timeout_secs: 8,
        connect_timeout_secs: 3,
        request_timeout_secs: 8,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 65536,
        allow_localhost: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_name_prefixes: vec!["search_".to_owned()],
        allowed_tool_names: vec![],
        allowed_resource_uri_prefixes: vec!["https://mcp.example.test/resources/".to_owned()],
        read_only: true,
        operator_attest_read_only: false,
        trust_state: None,
        oauth_registration: None,
        ..Default::default()
    }
}

fn metadata() -> Result<McpOAuthMetadata> {
    McpOAuthMetadata::new(McpOAuthMetadataInput {
        issuer: "https://issuer.example".to_owned(),
        authorization_endpoint: "https://issuer.example/authorize".to_owned(),
        device_authorization_endpoint: "https://issuer.example/device".to_owned(),
        token_endpoint: "https://issuer.example/token".to_owned(),
        revocation_endpoint: None,
    })
}

fn sample_binding() -> Result<McpOAuthTokenBinding> {
    McpOAuthTokenBinding::new(McpOAuthTokenBindingInput {
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new("docs_http")?,
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        config_digest: CONFIG_DIGEST.to_owned(),
        metadata_digest: METADATA_DIGEST.to_owned(),
    })
}

fn temp_sqlite_database_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn unique_workspace(prefix: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()))
}
