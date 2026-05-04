use anyhow::Result;
use zen_agent_proto::control::{
    health_control_client::HealthControlClient, runtime_control_client::RuntimeControlClient,
    session_control_client::SessionControlClient, task_control_client::TaskControlClient,
    GetSessionRequest, GetSessionShellRequest, GetSessionTranscriptRequest, GetVersionRequest,
    HealthCheckRequest, ListTasksRequest,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlPlaneStatusSnapshot {
    pub service_name: String,
    pub status: String,
    pub crate_version: String,
    pub protocol_version: String,
    pub phase: String,
    pub session_store_ready: bool,
    pub supported_rpcs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptItemSnapshot {
    pub sequence_no: u64,
    pub role: String,
    pub text: String,
    pub source_event_type: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTranscriptSnapshot {
    pub session_id: String,
    pub items: Vec<TranscriptItemSnapshot>,
    pub runtime_event_count: u64,
    pub last_event_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: u64,
    pub last_event_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
    pub task_id: String,
    pub session_id: String,
    pub lifecycle_state: String,
    pub input_text: String,
    pub last_event_type: String,
    pub latest_approval_request_state: String,
    pub latest_background_job_state: String,
}

pub async fn fetch_status_snapshot(endpoint: String) -> Result<ControlPlaneStatusSnapshot> {
    let mut health = HealthControlClient::connect(endpoint.clone()).await?;
    let mut version = RuntimeControlClient::connect(endpoint.clone()).await?;
    let mut session = SessionControlClient::connect(endpoint).await?;

    let health = health.check(HealthCheckRequest {}).await?.into_inner();
    let version = version
        .get_version(GetVersionRequest {})
        .await?
        .into_inner();
    let session = session
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();

    Ok(ControlPlaneStatusSnapshot {
        service_name: health.service_name,
        status: health.status,
        crate_version: version.crate_version,
        protocol_version: version.protocol_version,
        phase: version.phase,
        session_store_ready: session.session_store_ready,
        supported_rpcs: session.supported_rpcs,
    })
}

pub async fn fetch_session_transcript(
    endpoint: String,
    session_id: String,
) -> Result<SessionTranscriptSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session
        .get_session_transcript(GetSessionTranscriptRequest { session_id })
        .await?
        .into_inner();

    Ok(SessionTranscriptSnapshot {
        session_id: reply.session_id,
        items: reply
            .items
            .into_iter()
            .map(|item| TranscriptItemSnapshot {
                sequence_no: item.sequence_no,
                role: item.role,
                text: item.text,
                source_event_type: item.source_event_type,
                recorded_at: item.recorded_at,
            })
            .collect(),
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
    })
}

pub async fn fetch_session_snapshot(
    endpoint: String,
    session_id: String,
) -> Result<SessionSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session
        .get_session(GetSessionRequest { session_id })
        .await?
        .into_inner();

    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
    })
}

pub async fn fetch_tasks_snapshot(endpoint: String) -> Result<Vec<TaskSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks.list_tasks(ListTasksRequest {}).await?.into_inner();
    Ok(reply
        .tasks
        .into_iter()
        .map(|task| TaskSnapshot {
            task_id: task.task_id,
            session_id: task.session_id,
            lifecycle_state: task.lifecycle_state,
            input_text: task.input_text,
            last_event_type: task.last_event_type,
            latest_approval_request_state: task.latest_approval_request_state,
            latest_background_job_state: task.latest_background_job_state,
        })
        .collect())
}
