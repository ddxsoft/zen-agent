use crate::error::ClientError;
use crate::snapshots::{RuntimeEventSnapshot, TaskEventSnapshot};
use tokio::time::{timeout, Duration};
use tonic::Streaming;
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, task_control_client::TaskControlClient,
    WatchSessionEventsReply, WatchSessionEventsRequest, WatchTaskEventsRequest,
};

pub struct SessionEventStream {
    inner: Streaming<WatchSessionEventsReply>,
}

impl SessionEventStream {
    pub async fn next_event(&mut self) -> Result<Option<RuntimeEventSnapshot>, ClientError> {
        let Some(reply) = self
            .inner
            .message()
            .await
            .map_err(crate::connect::map_status)?
        else {
            return Ok(None);
        };
        Ok(Some(map_watch_session_event_reply(reply)))
    }
}

pub async fn watch_session_events_stream(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    replay_limit: u32,
) -> Result<SessionEventStream, ClientError> {
    let channel = crate::connect::connect_stream_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let stream = session
        .watch_session_events(WatchSessionEventsRequest {
            session_id,
            after_sequence_no,
            replay_limit,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(SessionEventStream { inner: stream })
}

pub async fn watch_session_events_until(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    replay_limit: u32,
    limit: usize,
) -> Result<Vec<RuntimeEventSnapshot>, ClientError> {
    let channel = crate::connect::connect_stream_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let mut stream = session
        .watch_session_events(WatchSessionEventsRequest {
            session_id,
            after_sequence_no,
            replay_limit,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    let mut events = Vec::new();

    while events.len() < limit {
        let next = timeout(Duration::from_millis(250), stream.message()).await;
        let Some(event) = (match next {
            Ok(reply) => reply.map_err(crate::connect::map_status)?,
            Err(_) => break,
        }) else {
            break;
        };
        events.push(map_watch_session_event_reply(event));
    }

    Ok(events)
}

fn map_watch_session_event_reply(event: WatchSessionEventsReply) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: event.session_id,
        sequence_no: event.sequence_no,
        event_type: event.event_type,
        payload_json: event.payload_json,
        recorded_at: event.recorded_at,
        requested_after_sequence_no: event.requested_after_sequence_no,
        latest_sequence_no: event.latest_sequence_no,
        replay_kind: event.replay_kind,
        stream_terminal: event.stream_terminal,
    }
}

#[doc(hidden)]
pub fn map_watch_session_event_reply_for_test(
    event: WatchSessionEventsReply,
) -> RuntimeEventSnapshot {
    map_watch_session_event_reply(event)
}

pub async fn watch_task_events_until(
    endpoint: String,
    task_id: String,
    after_sequence_no: u64,
    limit: usize,
) -> Result<Vec<TaskEventSnapshot>, ClientError> {
    let channel = crate::connect::connect_stream_channel(endpoint.as_str()).await?;
    let mut tasks = TaskControlClient::new(channel);
    let mut stream = tasks
        .watch_task_events(WatchTaskEventsRequest {
            task_id,
            after_sequence_no,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    let mut events = Vec::new();

    while events.len() < limit {
        let Some(event) = stream.message().await.map_err(crate::connect::map_status)? else {
            break;
        };
        events.push(TaskEventSnapshot {
            task_id: event.task_id,
            sequence_no: event.sequence_no,
            event_type: event.event_type,
            payload_json: event.payload_json,
            recorded_at: event.recorded_at,
        });
    }

    Ok(events)
}
