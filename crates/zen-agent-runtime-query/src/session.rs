use std::{path::PathBuf, sync::Arc};

use anyhow::{anyhow, Result};
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalRequestRecord, BackgroundJobRecord, RuntimeEventKind, RuntimeEventRecord, SessionId,
    SessionLifecycleState, SessionRecord, TaskRecord, UserPromptSubmittedPayload,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, BackgroundJobStorePort, LegacyApprovalHistoryReader,
    RuntimeEventStorePort, SessionListQuery, SessionStorePort, TaskStorePort,
};

use crate::{latest_approval_status, session_title::format_session_list_title};

#[derive(Clone)]
pub struct SessionQueryPorts {
    pub sessions: Arc<dyn SessionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub tasks: Arc<dyn TaskStorePort>,
    pub approvals: Arc<dyn LegacyApprovalHistoryReader>,
    pub scoped_approvals: Option<Arc<dyn ApprovalAuthorityStorePort>>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
}

#[derive(Clone)]
pub struct SessionQueries {
    ports: SessionQueryPorts,
}

impl SessionQueries {
    pub fn new(ports: SessionQueryPorts) -> Self {
        Self { ports }
    }

    pub async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        if self.ports.sessions.is_internal_subagent_session(&session_id).await? {
            return Ok(None);
        }
        let Some(session) = self.ports.sessions.get_session(&session_id).await? else {
            return Ok(None);
        };
        let summary = self
            .ports
            .runtime_events
            .summarize_session_events(&session_id)
            .await?;
        let latest_task = self
            .ports
            .tasks
            .get_latest_task_for_session(&session_id)
            .await?;
        let latest_approval = self
            .ports
            .approvals
            .get_latest_approval_for_session(&session_id)
            .await?;
        let latest_background_job = self
            .ports
            .background_jobs
            .get_latest_background_job_for_session(&session_id)
            .await?;
        let mut snapshot = build_session_snapshot_from_summary(
            &session,
            &summary,
            latest_task.as_ref(),
            latest_approval.as_ref(),
            latest_background_job.as_ref(),
        );
        if let (Some(task), Some(scoped)) =
            (latest_task.as_ref(), self.ports.scoped_approvals.as_ref())
        {
            if let Some((id, state)) =
                latest_approval_status(scoped.as_ref(), &task.task_id).await?
            {
                snapshot.latest_approval_request_id = Some(id);
                snapshot.latest_approval_request_state = Some(state);
            }
        }
        Ok(Some(snapshot))
    }

    pub async fn list_sessions(
        &self,
        limit: usize,
        status_filter: Option<String>,
    ) -> Result<SessionListSnapshot> {
        let status_filter = status_filter
            .filter(|value| !value.trim().is_empty())
            .map(|value| parse_session_lifecycle_filter(&value))
            .transpose()?;
        let sessions = self
            .ports
            .sessions
            .list_sessions(SessionListQuery {
                limit,
                status_filter,
            })
            .await?;
        let session_ids = sessions
            .iter()
            .map(|session| session.session_id.clone())
            .collect::<Vec<_>>();
        let summaries = self
            .ports
            .runtime_events
            .summarize_sessions(&session_ids)
            .await?;
        let first_prompts = self
            .ports
            .runtime_events
            .first_session_events_by_kind(
                &session_ids,
                RuntimeEventKind::UserPromptSubmitted.as_str(),
            )
            .await?;
        let mut items = Vec::with_capacity(sessions.len());
        for session in sessions {
            let summary = summaries
                .get(&session.session_id)
                .cloned()
                .unwrap_or_default();
            let last_activity_at = summary
                .last_recorded_at
                .unwrap_or(session.updated_at)
                .format(&time::format_description::well_known::Rfc3339)?;
            let last_event_type = summary.last_event_kind.clone();
            let first_prompt = first_prompts
                .get(&session.session_id)
                .and_then(|event| {
                    serde_json::from_str::<UserPromptSubmittedPayload>(&event.payload_json).ok()
                })
                .map(|payload| payload.prompt_text);
            items.push(SessionListItemSnapshot {
                session_id: session.session_id.0.to_string(),
                lifecycle_state: session.lifecycle_state.as_str().to_owned(),
                workspace_id: session.workspace_id,
                authorization_root: session.authorization_root,
                working_directory: session.working_directory,
                runtime_event_count: summary.event_count,
                title_summary: format_session_list_title(
                    &session.session_id.0.to_string(),
                    first_prompt.as_deref(),
                ),
                last_event_type,
                last_activity_at,
            });
        }
        Ok(SessionListSnapshot { items })
    }
}

fn parse_session_lifecycle_filter(value: &str) -> Result<SessionLifecycleState> {
    match value.trim().to_ascii_uppercase().as_str() {
        "IDLE" => Ok(SessionLifecycleState::Idle),
        "INTERRUPTED" => Ok(SessionLifecycleState::Interrupted),
        other => Err(anyhow!("unsupported session status_filter: {other}")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRuntimeSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
    pub latest_task_id: Option<String>,
    pub latest_task_lifecycle_state: Option<String>,
    pub latest_approval_request_id: Option<String>,
    pub latest_approval_request_state: Option<String>,
    pub latest_background_job_id: Option<String>,
    pub latest_background_job_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListItemSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
    pub last_activity_at: String,
    pub title_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListSnapshot {
    pub items: Vec<SessionListItemSnapshot>,
}

pub fn build_session_snapshot(
    session: &SessionRecord,
    events: &[RuntimeEventRecord],
    latest_task: Option<&TaskRecord>,
    latest_approval: Option<&ApprovalRequestRecord>,
    latest_background_job: Option<&BackgroundJobRecord>,
) -> SessionRuntimeSnapshot {
    build_session_snapshot_from_summary(
        session,
        &zen_agent_ports::SessionRuntimeEventSummary {
            event_count: events.len(),
            last_sequence_no: events.last().map(|event| event.sequence_no),
            last_event_kind: events
                .last()
                .map(|event| event.event_kind.as_str().to_owned()),
            last_recorded_at: events.last().map(|event| event.recorded_at),
        },
        latest_task,
        latest_approval,
        latest_background_job,
    )
}

fn build_session_snapshot_from_summary(
    session: &SessionRecord,
    summary: &zen_agent_ports::SessionRuntimeEventSummary,
    latest_task: Option<&TaskRecord>,
    latest_approval: Option<&ApprovalRequestRecord>,
    latest_background_job: Option<&BackgroundJobRecord>,
) -> SessionRuntimeSnapshot {
    SessionRuntimeSnapshot {
        session_id: session.session_id.0.to_string(),
        lifecycle_state: session.lifecycle_state.as_str().to_owned(),
        workspace_id: session.workspace_id.clone(),
        authorization_root: session.authorization_root.clone(),
        working_directory: session.working_directory.clone(),
        runtime_event_count: summary.event_count,
        last_event_type: summary.last_event_kind.clone(),
        latest_task_id: latest_task.map(|task| task.task_id.0.to_string()),
        latest_task_lifecycle_state: latest_task
            .map(|task| task.lifecycle_state.as_str().to_owned()),
        latest_approval_request_id: latest_approval
            .map(|approval| approval.approval_request_id.0.to_string()),
        latest_approval_request_state: latest_approval
            .map(|approval| approval.approval_state.as_str().to_owned()),
        latest_background_job_id: latest_background_job
            .map(|background_job| background_job.background_job_id.0.to_string()),
        latest_background_job_state: latest_background_job
            .map(|background_job| background_job.lifecycle_state.as_str().to_owned()),
    }
}
