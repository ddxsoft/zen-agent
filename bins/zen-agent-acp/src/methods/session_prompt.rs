use agent_client_protocol::schema::v1::{
    ContentBlock, ContentChunk, PromptRequest, PromptResponse, SessionUpdate, StopReason,
    TextContent,
};
use async_trait::async_trait;
use tokio::time::{timeout, timeout_at, Instant};
use uuid::Uuid;
use zen_agent_client::RuntimeEventSnapshot;

use crate::{
    approval_projection::{
        ApprovalCorrelation, ApprovalTerminalCoordinator, DeniedTerminalDecision,
    },
    error::{BridgeError, BridgeErrorKind},
    map::{
        content::map_content_blocks,
        events::{map_zen_event, MappedZenEvent, ToolProjectionEvent},
        tool_calls::map_projection_action,
    },
    session_runtime::{AcpSessionRegistry, PendingApprovalShutdown},
    tool_projection::ToolProjectionLedger,
    turn::{
        InFlightTurn, PreCorrelationBuffer, SequenceDecision, SequenceTracker, TurnRuntimeConfig,
        TurnState,
    },
    zen_client::{ApprovalDecisionInput, ZenSessionPort, ZenTurnPort},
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
    async fn send_update_acked(
        &self,
        acp_session_id: &str,
        update: SessionUpdate,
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

    if let Err(error) = &result {
        let _ = registry
            .quarantine_session(&acp_session_id, error.public_code())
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
    registry.mark_submit_confirmed(acp_session_id).await?;

    let mut sequence = SequenceTracker::new(turn_start_cursor);
    let mut ledger = ToolProjectionLedger::new(turn_id);
    let mut pending_approval = None;
    for event in prebuffer.drain().collect::<Vec<_>>() {
        if let Some(response) = process_event(
            acp_session_id,
            turn_id,
            event,
            registry,
            turns,
            updates,
            config,
            &mut sequence,
            &mut ledger,
            &mut pending_approval,
        )
        .await?
        {
            return Ok(response);
        }
    }
    loop {
        let events = if let Some(approval) = pending_approval.as_mut() {
            match timeout_at(approval.confirm_deadline(), watcher.next_batch()).await {
                Ok(events) => events?,
                Err(_) => {
                    if let DeniedTerminalDecision::EmitDenied { tool_call_id } =
                        approval.on_deadline()
                    {
                        emit_synthetic_denied_acked(
                            acp_session_id,
                            sequence.last_sequence().saturating_add(1),
                            &tool_call_id,
                            &mut ledger,
                            updates,
                        )
                        .await?;
                        approval.mark_synthetic_terminal_acked(&tool_call_id)?;
                    }
                    return finish_refusal(acp_session_id, registry, approval).await;
                }
            }
        } else {
            watcher.next_batch().await?
        };
        for event in events {
            if let Some(response) = process_event(
                acp_session_id,
                turn_id,
                event,
                registry,
                turns,
                updates,
                config,
                &mut sequence,
                &mut ledger,
                &mut pending_approval,
            )
            .await?
            {
                return Ok(response);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn process_event(
    acp_session_id: &str,
    turn_id: &str,
    event: RuntimeEventSnapshot,
    registry: &AcpSessionRegistry,
    turns: &dyn ZenTurnPort,
    updates: &dyn AcpUpdatePort,
    config: TurnRuntimeConfig,
    sequence: &mut SequenceTracker,
    ledger: &mut ToolProjectionLedger,
    pending_approval: &mut Option<ApprovalTerminalCoordinator>,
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
    let mapped = match map_zen_event(&event, turn_id) {
        Ok(mapped) => mapped,
        Err(error) => {
            record_projection_failure(acp_session_id, turn_id, &event, registry, &error).await;
            return Err(error);
        }
    };
    match mapped {
        MappedZenEvent::AgentText { text, .. } => {
            updates
                .send_update_acked(
                    acp_session_id,
                    SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(
                        TextContent::new(text),
                    ))),
                )
                .await?;
            Ok(None)
        }
        MappedZenEvent::Completed { .. } => {
            if !ledger.all_terminal() {
                let error = BridgeError::new(
                    BridgeErrorKind::Internal,
                    "acp.tool_projection.invalid_transition",
                );
                record_projection_failure(acp_session_id, turn_id, &event, registry, &error).await;
                return Err(error);
            }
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
        MappedZenEvent::ApprovalRequired {
            approval_request_id,
            turn_id: event_turn_id,
            tool_call_id,
            ..
        } => {
            if !ledger.contains(&tool_call_id) {
                let error = BridgeError::new(
                    BridgeErrorKind::Internal,
                    "acp.tool_projection.invalid_transition",
                );
                record_projection_failure(acp_session_id, turn_id, &event, registry, &error).await;
                return Err(error);
            }
            let session = registry
                .get_by_acp(acp_session_id)
                .await
                .ok_or_else(state_conflict)?;
            let zen_session_id = session.zen_session_id.clone();
            let current = session
                .in_flight
                .map(|turn| turn.state)
                .ok_or_else(state_conflict)?;
            if !matches!(
                current,
                TurnState::Streaming | TurnState::CancellingUnsupported
            ) || !registry
                .transition_turn(acp_session_id, current, TurnState::DenyingApproval)
                .await?
            {
                return Err(state_conflict());
            }
            registry
                .register_pending_approval(PendingApprovalShutdown {
                    acp_session_id: acp_session_id.to_owned(),
                    approval_request_id: approval_request_id.clone(),
                    turn_id: event_turn_id.clone(),
                    tool_call_id: tool_call_id.clone(),
                })
                .await?;
            if !registry.claim_pending_approval_deny(acp_session_id).await? {
                return Err(BridgeError::new(
                    BridgeErrorKind::SessionConflict,
                    "acp.approval.deny_already_claimed",
                ));
            }
            let decision = ApprovalDecisionInput {
                approval_request_id: approval_request_id.clone(),
                zen_session_id,
                turn_id: event_turn_id.clone(),
                tool_call_id: tool_call_id.clone(),
                request_id: format!("{approval_request_id}:decision"),
                decision: "deny".into(),
                note: "acp_v0150_fail_closed".into(),
            };
            let reply = deny_with_retry(turns, &decision, config).await?;
            if reply.approval_request_id != approval_request_id
                || !reply.approval_state.eq_ignore_ascii_case("denied")
                || reply.session_id != decision.zen_session_id
                || reply.turn_id != decision.turn_id
                || reply.tool_call_id != decision.tool_call_id
                || reply.request_id != decision.request_id
            {
                return Err(BridgeError::new(
                    BridgeErrorKind::Internal,
                    "acp.approval.deny_unconfirmed",
                ));
            }
            registry
                .complete_pending_approval_deny(acp_session_id)
                .await?;
            *pending_approval = Some(ApprovalTerminalCoordinator::new_confirmed(
                ApprovalCorrelation {
                    approval_request_id,
                    turn_id: event_turn_id,
                    tool_call_id,
                },
                Instant::now() + config.approval_confirm_timeout,
            ));
            Ok(None)
        }
        MappedZenEvent::ApprovalResolved {
            approval_request_id,
            turn_id: event_turn_id,
            tool_call_id,
            resolution: crate::permission::ApprovalResolution::Denied,
            ..
        } => {
            let approval = pending_approval.as_mut().ok_or_else(|| {
                BridgeError::new(BridgeErrorKind::Internal, "acp.approval.deny_unconfirmed")
            })?;
            match approval.observe_resolved(&approval_request_id, &event_turn_id, &tool_call_id)? {
                DeniedTerminalDecision::EmitDenied { tool_call_id } => {
                    emit_synthetic_denied_acked(
                        acp_session_id,
                        event.sequence_no,
                        &tool_call_id,
                        ledger,
                        updates,
                    )
                    .await?;
                    approval.mark_synthetic_terminal_acked(&tool_call_id)?;
                }
                DeniedTerminalDecision::AlreadyAcked => {}
            }
            Ok(Some(
                finish_refusal(acp_session_id, registry, approval).await?,
            ))
        }
        MappedZenEvent::ApprovalResolved {
            resolution: crate::permission::ApprovalResolution::Approved,
            ..
        } => Ok(None),
        MappedZenEvent::ToolCall(tool_event) => {
            if let ToolProjectionEvent::Completed {
                sequence, terminal, ..
            } = &tool_event
            {
                if let Some(reason_code) = terminal.diagnostic_reason {
                    record_projection_diagnostic(
                        acp_session_id,
                        turn_id,
                        *sequence,
                        "ToolCallCompleted",
                        terminal.output_summary.len(),
                        false,
                        registry,
                        reason_code,
                    )
                    .await;
                }
            }
            let denied_identity = match &tool_event {
                ToolProjectionEvent::Completed {
                    turn_id,
                    tool_call_id,
                    terminal,
                    ..
                } if terminal.failure_reason
                    == Some(crate::map::tool_calls::ToolFailureReason::Denied) =>
                {
                    Some((turn_id.clone(), tool_call_id.clone()))
                }
                _ => None,
            };
            let actions = match ledger.observe(tool_event) {
                Ok(actions) => actions,
                Err(error) => {
                    record_projection_failure(acp_session_id, turn_id, &event, registry, &error)
                        .await;
                    return Err(error);
                }
            };
            send_projection_actions_acked(acp_session_id, actions, updates).await?;
            if let Some((event_turn_id, tool_call_id)) = denied_identity {
                if let Some(approval) = pending_approval.as_mut() {
                    approval.observe_completion_acked(&event_turn_id, &tool_call_id, true)?;
                    return Ok(Some(
                        finish_refusal(acp_session_id, registry, approval).await?,
                    ));
                }
            }
            Ok(None)
        }
        MappedZenEvent::Ignored { reason, .. } => {
            if reason == crate::map::events::EventIgnoreReason::WrongTurn {
                registry.record_wrong_turn().await;
            }
            Ok(None)
        }
    }
}

async fn record_projection_failure(
    acp_session_id: &str,
    turn_id: &str,
    event: &RuntimeEventSnapshot,
    registry: &AcpSessionRegistry,
    error: &BridgeError,
) {
    record_projection_diagnostic(
        acp_session_id,
        turn_id,
        event.sequence_no,
        projection_event_kind(&event.event_type),
        event.payload_json.len(),
        false,
        registry,
        error.public_code(),
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn record_projection_diagnostic(
    acp_session_id: &str,
    turn_id: &str,
    sequence: u64,
    event_kind: &'static str,
    projection_bytes: usize,
    truncated: bool,
    registry: &AcpSessionRegistry,
    reason_code: &'static str,
) {
    registry
        .record_tool_projection_failure(
            reason_code,
            sequence,
            event_kind,
            projection_bytes,
            truncated,
        )
        .await;
    tracing::warn!(
        session_hash = %short_hash(acp_session_id),
        turn_hash = %short_hash(turn_id),
        sequence,
        event_kind,
        reason_code,
        projection_bytes,
        truncated,
        "acp tool projection failure"
    );
}

fn projection_event_kind(event_kind: &str) -> &'static str {
    match event_kind {
        "ApprovalRequired" => "ApprovalRequired",
        "ApprovalResolved" => "ApprovalResolved",
        "ToolCallRequested" => "ToolCallRequested",
        "ToolCallStarted" => "ToolCallStarted",
        "ToolCallCompleted" => "ToolCallCompleted",
        _ => "Unknown",
    }
}

fn short_hash(value: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

async fn send_projection_actions_acked(
    acp_session_id: &str,
    actions: Vec<crate::tool_projection::ProjectionAction>,
    updates: &dyn AcpUpdatePort,
) -> Result<Option<WriteToken>, BridgeError> {
    let mut last_token = None;
    for action in actions {
        if let Some(update) = map_projection_action(action)? {
            last_token = Some(updates.send_update_acked(acp_session_id, update).await?);
        }
    }
    Ok(last_token)
}

async fn emit_synthetic_denied_acked(
    acp_session_id: &str,
    sequence: u64,
    tool_call_id: &str,
    ledger: &mut ToolProjectionLedger,
    updates: &dyn AcpUpdatePort,
) -> Result<WriteToken, BridgeError> {
    send_projection_actions_acked(
        acp_session_id,
        ledger.terminalize_denied(sequence, tool_call_id)?,
        updates,
    )
    .await?
    .ok_or_else(|| BridgeError::new(BridgeErrorKind::Internal, "acp.writer.empty_update"))
}

async fn finish_refusal(
    acp_session_id: &str,
    registry: &AcpSessionRegistry,
    approval: &ApprovalTerminalCoordinator,
) -> Result<PromptResponse, BridgeError> {
    if !approval.ready_to_refuse() || !registry.finish_confirmed_denial(acp_session_id).await? {
        return Err(state_conflict());
    }
    Ok(PromptResponse::new(StopReason::Refusal))
}

async fn deny_with_retry(
    turns: &dyn ZenTurnPort,
    input: &ApprovalDecisionInput,
    config: TurnRuntimeConfig,
) -> Result<zen_agent_client::ApprovalResponseSnapshot, BridgeError> {
    for attempt in 0..2 {
        let result = timeout(
            config.approval_rpc_timeout,
            turns.respond_approval(input.clone()),
        )
        .await
        .map_err(|_| {
            BridgeError::new(
                BridgeErrorKind::ServiceUnavailable,
                "zen.service.unavailable",
            )
        })
        .and_then(|result| result);
        match result {
            Ok(reply) => return Ok(reply),
            Err(error) if attempt == 0 && error.is_retryable_service_unavailable() => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("bounded approval loop returns on the second attempt")
}

fn state_conflict() -> BridgeError {
    BridgeError::new(BridgeErrorKind::SessionConflict, "acp.turn.state_conflict")
}
