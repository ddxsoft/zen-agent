use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId,
    McpOAuthDeviceAuthorizationJobState, McpOAuthGrantPolicy, McpOAuthMetadata,
    McpOAuthMetadataInput, McpOAuthRegistration, McpOAuthRegistrationInput, McpOAuthTokenMaterial,
    McpServerId, WorkspaceId,
};
use zen_agent_ports::{
    McpOAuthAuthorizationWorkflowPort, McpOAuthDeviceAuthorizationStart,
    McpOAuthDeviceAuthorizationStartRequest, McpOAuthDevicePollOutcome, McpOAuthDevicePollRequest,
    McpOAuthMetadataDiscoveryRequest,
};

const METADATA_DIGEST: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const DEVICE_CODE_SENTINEL: &str = "DEVICE_CODE_M2_FINAL_SENTINEL";
const USER_CODE_SENTINEL: &str = "USER_CODE_M2_FINAL_SENTINEL";
const ACCESS_TOKEN_SENTINEL: &str = "ACCESS_TOKEN_M2_FINAL_SENTINEL";
const REFRESH_TOKEN_SENTINEL: &str = "REFRESH_TOKEN_M2_FINAL_SENTINEL";

#[derive(Default)]
struct FakeWorkflow {
    jobs: Arc<Mutex<Vec<McpOAuthDeviceAuthorizationJob>>>,
    poll_count: Arc<Mutex<u32>>,
}

#[async_trait]
impl McpOAuthAuthorizationWorkflowPort for FakeWorkflow {
    async fn discover_metadata(
        &self,
        request: McpOAuthMetadataDiscoveryRequest,
    ) -> Result<McpOAuthMetadata> {
        assert_eq!(request.expected_issuer, "https://issuer.example");
        McpOAuthMetadata::new(McpOAuthMetadataInput {
            issuer: request.expected_issuer,
            authorization_endpoint: "https://issuer.example/authorize".to_owned(),
            device_authorization_endpoint: "https://issuer.example/device".to_owned(),
            token_endpoint: "https://issuer.example/token".to_owned(),
            revocation_endpoint: None,
        })
    }

    async fn start_device_authorization(
        &self,
        request: McpOAuthDeviceAuthorizationStartRequest,
    ) -> Result<McpOAuthDeviceAuthorizationStart> {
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
        self.jobs
            .lock()
            .expect("job lock poisoned")
            .push(job.clone());
        Ok(McpOAuthDeviceAuthorizationStart {
            job,
            verification_uri: "https://issuer.example/verify".to_owned(),
            user_code: USER_CODE_SENTINEL.to_owned(),
            poll_interval_secs: 5,
        })
    }

    async fn poll_device_authorization(
        &self,
        request: McpOAuthDevicePollRequest,
    ) -> Result<McpOAuthDevicePollOutcome> {
        let mut poll_count = self.poll_count.lock().expect("poll lock poisoned");
        *poll_count += 1;
        let next_state = match *poll_count {
            1 => McpOAuthDeviceAuthorizationJobState::Pending,
            2 => McpOAuthDeviceAuthorizationJobState::SlowDown,
            _ => McpOAuthDeviceAuthorizationJobState::Authorized,
        };

        let mut jobs = self.jobs.lock().expect("job lock poisoned");
        let job = jobs
            .iter_mut()
            .find(|job| job.job_id == request.job_id)
            .expect("job exists");
        job.state = next_state;
        job.reason_code = Some(job.state.as_reason_code().to_owned());

        Ok(match job.state {
            McpOAuthDeviceAuthorizationJobState::Authorized => {
                McpOAuthDevicePollOutcome::Authorized {
                    job: job.clone(),
                    token_material: McpOAuthTokenMaterial::new(
                        ACCESS_TOKEN_SENTINEL.to_owned(),
                        Some(REFRESH_TOKEN_SENTINEL.to_owned()),
                        None,
                    )?,
                }
            }
            McpOAuthDeviceAuthorizationJobState::SlowDown => McpOAuthDevicePollOutcome::SlowDown {
                job: job.clone(),
                poll_interval_secs: job.poll_interval_secs + 5,
            },
            McpOAuthDeviceAuthorizationJobState::Denied => {
                McpOAuthDevicePollOutcome::Denied { job: job.clone() }
            }
            McpOAuthDeviceAuthorizationJobState::Expired => {
                McpOAuthDevicePollOutcome::Expired { job: job.clone() }
            }
            McpOAuthDeviceAuthorizationJobState::Pending => {
                McpOAuthDevicePollOutcome::Pending { job: job.clone() }
            }
        })
    }

    async fn authorization_job_status(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        Ok(self
            .jobs
            .lock()
            .expect("job lock poisoned")
            .iter()
            .find(|job| &job.job_id == job_id)
            .cloned())
    }
}

#[tokio::test]
async fn oauth_device_workflow_port_keeps_public_status_redacted() -> Result<()> {
    let workflow = FakeWorkflow::default();
    let metadata = workflow
        .discover_metadata(McpOAuthMetadataDiscoveryRequest {
            metadata_url: "http://127.0.0.1/.well-known/oauth-authorization-server".to_owned(),
            expected_issuer: "https://issuer.example".to_owned(),
        })
        .await?;
    let registration = McpOAuthRegistration::new(McpOAuthRegistrationInput {
        issuer: metadata.issuer().to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        resource: None,
        grant_policy: McpOAuthGrantPolicy::DeviceAuthorization,
        metadata_digest: METADATA_DIGEST.to_owned(),
    })?;
    let binding = registration.to_token_binding(
        WorkspaceId("default".to_owned()),
        McpServerId::new("docs")?,
        "1111111111111111111111111111111111111111111111111111111111111111".to_owned(),
    )?;

    let started = workflow
        .start_device_authorization(McpOAuthDeviceAuthorizationStartRequest {
            workspace_id: WorkspaceId("default".to_owned()),
            server_id: McpServerId::new("docs")?,
            binding,
            metadata,
            registration,
        })
        .await?;
    assert_eq!(started.user_code, USER_CODE_SENTINEL);

    let public_status = workflow
        .authorization_job_status(&started.job.job_id)
        .await?
        .expect("job status");
    let rendered_status = format!(
        "{public_status:?}{}",
        serde_json::to_string(&public_status)?
    );
    assert!(!rendered_status.contains(USER_CODE_SENTINEL));
    assert!(!rendered_status.contains(DEVICE_CODE_SENTINEL));

    let pending = workflow
        .poll_device_authorization(McpOAuthDevicePollRequest {
            job_id: started.job.job_id.clone(),
        })
        .await?;
    assert!(matches!(pending, McpOAuthDevicePollOutcome::Pending { .. }));

    let slow_down = workflow
        .poll_device_authorization(McpOAuthDevicePollRequest {
            job_id: started.job.job_id.clone(),
        })
        .await?;
    assert!(matches!(
        slow_down,
        McpOAuthDevicePollOutcome::SlowDown { .. }
    ));

    let authorized = workflow
        .poll_device_authorization(McpOAuthDevicePollRequest {
            job_id: started.job.job_id,
        })
        .await?;
    let McpOAuthDevicePollOutcome::Authorized {
        job,
        token_material,
    } = authorized
    else {
        panic!("expected authorized outcome");
    };
    assert_eq!(token_material.access_token(), ACCESS_TOKEN_SENTINEL);
    let public_rendered = format!("{job:?}{}", serde_json::to_string(&job)?);
    assert!(!public_rendered.contains(ACCESS_TOKEN_SENTINEL));
    assert!(!public_rendered.contains(REFRESH_TOKEN_SENTINEL));

    Ok(())
}
