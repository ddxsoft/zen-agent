use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_core::{compress_transcript_for_context, ContextCompressionPolicy};
use zen_agent_domain::{
    CompressionTriggerReason, ProjectionLifecycleSource, RuntimeEventRecord,
    SessionContextProjectionRecord, SessionId,
};
use zen_agent_ports::{ContextProjectionStorePort, RuntimeEventStorePort};

use crate::transcript_projection::project_transcript;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPromptContext {
    pub compressed_block: Option<String>,
    pub replay_events: Vec<RuntimeEventRecord>,
    pub through_sequence_no: Option<i64>,
    pub latest_sequence_no: i64,
    pub used_persisted_projection: bool,
    pub projection_source: String,
    pub source_first_sequence_no: Option<i64>,
    pub source_last_sequence_no: Option<i64>,
    pub source_event_count: usize,
    pub compression_reason: Option<String>,
}

pub async fn load_or_rebuild_session_prompt_context<E, P>(
    session_id: &SessionId,
    workspace_id: &str,
    event_store: &E,
    projection_store: &P,
    policy: &ContextCompressionPolicy,
) -> Result<SessionPromptContext>
where
    E: RuntimeEventStorePort,
    P: ContextProjectionStorePort,
{
    match projection_store.get_latest_session_projection(session_id).await {
        Ok(Some(projection)) => {
            let replay_events = event_store
                .list_session_events_after(session_id, projection.through_sequence_no)
                .await?;
            let latest_sequence_no = replay_events
                .last()
                .map(|event| event.sequence_no)
                .unwrap_or(projection.through_sequence_no);

            return Ok(SessionPromptContext {
                compressed_block: Some(projection.compressed_transcript),
                replay_events,
                through_sequence_no: Some(projection.through_sequence_no),
                latest_sequence_no,
                used_persisted_projection: true,
                projection_source: ProjectionLifecycleSource::Persisted.as_str().to_owned(),
                source_first_sequence_no: Some(projection.source_first_sequence_no),
                source_last_sequence_no: Some(projection.source_last_sequence_no),
                source_event_count: projection.source_event_count,
                compression_reason: Some(projection.compression_reason),
            });
        }
        Ok(None) => {}
        Err(_) => {
            let prior_events = event_store.list_session_events(session_id).await?;
            let latest_sequence_no = prior_events
                .last()
                .map(|event| event.sequence_no)
                .unwrap_or(0);

            return Ok(SessionPromptContext {
                compressed_block: None,
                replay_events: prior_events,
                through_sequence_no: None,
                latest_sequence_no,
                used_persisted_projection: false,
                projection_source: ProjectionLifecycleSource::Degraded.as_str().to_owned(),
                source_first_sequence_no: None,
                source_last_sequence_no: None,
                source_event_count: 0,
                compression_reason: None,
            });
        }
    }

    let prior_events = event_store.list_session_events(session_id).await?;
    let transcript_items = project_transcript(&prior_events)?;
    let decision = compress_transcript_for_context(&transcript_items, policy);
    let latest_sequence_no = prior_events
        .last()
        .map(|event| event.sequence_no)
        .unwrap_or(0);

    if let (Some(through_sequence_no), Some(compressed_transcript)) = (
        decision.through_sequence_no,
        decision.compressed_block.clone(),
    ) {
        let now = OffsetDateTime::now_utc();
        projection_store
            .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
                session_id.clone(),
                workspace_id.to_owned(),
                decision.source_first_sequence_no.unwrap_or(through_sequence_no),
                through_sequence_no,
                decision.source_event_count.max(1),
                decision
                    .compression_reason
                    .clone()
                    .unwrap_or_else(|| {
                        CompressionTriggerReason::ThresholdExceeded
                            .as_str()
                            .to_owned()
                    }),
                compressed_transcript,
                now,
            ))
            .await?;
    }

    let replay_events = match decision.through_sequence_no {
        Some(sequence_no) => prior_events
            .into_iter()
            .filter(|event| event.sequence_no > sequence_no)
            .collect(),
        None => prior_events,
    };

    let has_compressed_block = decision.compressed_block.is_some();
    Ok(SessionPromptContext {
        compressed_block: decision.compressed_block,
        replay_events,
        through_sequence_no: decision.through_sequence_no,
        latest_sequence_no,
        used_persisted_projection: false,
        projection_source: if has_compressed_block {
            ProjectionLifecycleSource::Rebuilt.as_str().to_owned()
        } else {
            ProjectionLifecycleSource::None.as_str().to_owned()
        },
        source_first_sequence_no: decision.source_first_sequence_no,
        source_last_sequence_no: decision.through_sequence_no,
        source_event_count: decision.source_event_count,
        compression_reason: decision.compression_reason,
    })
}
