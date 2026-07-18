use agent_client_protocol::schema::v1::{PromptRequest, PromptResponse, StopReason};
use async_trait::async_trait;
use tokio::time::timeout;
use uuid::Uuid;
use zen_agent_client::RuntimeEventSnapshot;

use crate::{
    error::{BridgeError, BridgeErrorKind},
    map::{
        content::map_content_blocks,
        events::{map_zen_event, MappedZenEvent},
    },
    session_runtime::AcpSessionRegistry,
    turn::{
        InFlightTurn, PreCorrelationBuffer, SequenceDecision, SequenceTracker, TurnRuntimeConfig,
        TurnState,
    },
    zen_client::{ZenSessionPort, ZenTurnPort},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct WriteToken(u64);

impl WriteToken {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn value(self) -> u64 {
        self.0
    }
}

#[async_trait]
pub trait AcpUpdatePort: Send + Sync {
    async fn send_agent_message_chunk_acked(
        &self,
        acp_session_id: &str,
        text: String,
    ) -> Result<WriteToken, BridgeError>;
}

pub async fn run_prompt_turn(
    request_id: String,
    request: PromptRequest,
    registry: &AcpSessionRegistry,
    sessions: &dyn ZenSessionPort,
    turns: &dyn ZenTurnPort,
    updates: &dyn AcpUpdatePort,
    config: TurnRuntimeConfig,
) -> Result<PromptResponse, BridgeError> {
    let acp_session_id = request.session_id.0.to_string();
    let session = registry.get_by_acp(&acp_session_id).await.ok_or_else(|| {
        BridgeError::new(BridgeErrorKind::SessionNotFound, "acp.session.not_found")
    })?;
    let prompt_text =
        map_content_blocks(&request.prompt, &session.zen_session_id, sessions).await?;
    let turn_id = Uuid::new_v4().to_string();
    registry
        .begin_turn(
            &acp_session_id,
            InFlightTurn::new(
                request_id,
                turn_id.clone(),
                session.cursor,
                config.prompt_timeout,
            ),
        )
        .await?;

    let result = timeout(
        config.prompt_timeout,
        run_started_turn(
            &acp_session_id,
            &session.zen_session_id,
            session.cursor,
            &turn_id,
            prompt_text,
            registry,
            turns,
            updates,
            config,
        ),
    )
    .await
    .map_err(|_| BridgeError::new(BridgeErrorKind::Internal, "acp.prompt.timeout"))
    .and_then(|result| result);

    if result.is_err() {
        let _ = registry
            .quarantine_session(&acp_session_id, "acp.turn.failed")
            .await;
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn run_started_turn(
    acp_session_id: &str,
    zen_session_id: &str,
    turn_start_cursor: u64,
    turn_id: &str,
    prompt_text: String,
    registry: &AcpSessionRegistry,
    turns: &dyn ZenTurnPort,
    updates: &dyn AcpUpdatePort,
    config: TurnRuntimeConfig,
) -> Result<PromptResponse, BridgeError> {
    let mut watcher = turns
        .establish_event_watcher(zen_session_id, turn_start_cursor)
        .await?;
    let mut prebuffer =
        PreCorrelationBuffer::new(config.prebuffer_max_events, config.prebuffer_max_bytes);
    let submit = turns.submit_prompt_with_turn(zen_session_id, turn_id, prompt_text);
    tokio::pin!(submit);
    let reply = loop {
        tokio::select! {
            reply = &mut submit => break reply?,
            events = watcher.next_batch() => {
                for event in events? {
                    prebuffer.push(event)?;
                }
            }
        }
    };
    if reply.turn_id.is_empty() || reply.turn_id != turn_id {
        return Err(BridgeError::new(
            BridgeErrorKind::Internal,
            "acp.prompt.turn_mismatch",
        ));
    }
    if !registry
        .transition_turn(acp_session_id, TurnState::Submitting, TurnState::Streaming)
        .await?
    {
        return Err(BridgeError::new(
            BridgeErrorKind::SessionConflict,
            "acp.turn.state_conflict",
        ));
    }

    let mut sequence = SequenceTracker::new(turn_start_cursor);
    for event in prebuffer.drain().collect::<Vec<_>>() {
        if let Some(response) = process_event(
            acp_session_id,
            turn_id,
            event,
            registry,
            updates,
            &mut sequence,
        )
        .await?
        {
            return Ok(response);
        }
    }
    loop {
        for event in watcher.next_batch().await? {
            if let Some(response) = process_event(
                acp_session_id,
                turn_id,
                event,
                registry,
                updates,
                &mut sequence,
            )
            .await?
            {
                return Ok(response);
            }
        }
    }
}

async fn process_event(
    acp_session_id: &str,
    turn_id: &str,
    event: RuntimeEventSnapshot,
    registry: &AcpSessionRegistry,
    updates: &dyn AcpUpdatePort,
    sequence: &mut SequenceTracker,
) -> Result<Option<PromptResponse>, BridgeError> {
    match sequence.observe(event.sequence_no)? {
        SequenceDecision::Duplicate => return Ok(None),
        SequenceDecision::Accept => {
            registry
                .advance_cursor(acp_session_id, event.sequence_no)
                .await?;
        }
        SequenceDecision::LegacyAccept => {}
    }
    match map_zen_event(&event, turn_id)? {
        MappedZenEvent::AgentText { text, .. } => {
            updates
                .send_agent_message_chunk_acked(acp_session_id, text)
                .await?;
            Ok(None)
        }
        MappedZenEvent::Completed { .. } => {
            let current = registry
                .get_by_acp(acp_session_id)
                .await
                .and_then(|state| state.in_flight)
                .map(|turn| turn.state)
                .ok_or_else(|| {
                    BridgeError::new(BridgeErrorKind::SessionConflict, "acp.turn.state_conflict")
                })?;
            if !matches!(
                current,
                TurnState::Streaming | TurnState::CancellingUnsupported
            ) || !registry
                .finish_turn(acp_session_id, current, TurnState::Completed)
                .await?
            {
                return Err(BridgeError::new(
                    BridgeErrorKind::SessionConflict,
                    "acp.turn.state_conflict",
                ));
            }
            Ok(Some(PromptResponse::new(StopReason::EndTurn)))
        }
        MappedZenEvent::ApprovalRequired { .. } | MappedZenEvent::ApprovalDenied { .. } => Err(
            BridgeError::new(BridgeErrorKind::Internal, "acp.approval.unsupported"),
        ),
        MappedZenEvent::Ignored { .. } => Ok(None),
    }
}
